use crate::{Error, Preview, ROWS, Request, selection};
use {arrow_array as arrays, arrow_cast as cast, arrow_schema as types};
mod batch {
    include!("batch.rs");
}
#[path = "ice_io.rs"]
mod io;
use futures_util::TryStreamExt;
use iceberg::{Catalog, TableIdent, table::StaticTable};
use rummio_storage::{Store, check_key};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub async fn iceberg_catalog(
    store: &Store,
    bucket: &str,
    root: &str,
    catalog: &dyn Catalog,
    id: &TableIdent,
    request: Request,
) -> Result<Preview, Error> {
    if root.is_empty() || !root.ends_with('/') {
        return Err(Error::External);
    }
    check_key(root)?;
    let table = catalog.load_table(id).await.map_err(|_| Error::Catalog)?;
    let location = table.metadata_location().ok_or(Error::Catalog)?;
    let key = catalog_key(location, bucket, root, request.version.as_deref())?;
    let mut p = iceberg_file(store, bucket, key, request).await?;
    p.details[0] = p.details[0].replacen("Fixed metadata", "Catalog", 1);
    Ok(p)
}

fn catalog_key<'a>(
    location: &'a str,
    bucket: &str,
    root: &str,
    version: Option<&str>,
) -> Result<&'a str, Error> {
    let key = io::key(location, bucket, root).ok_or(Error::External)?;
    if table_root(key)? != root {
        return Err(Error::External);
    }
    if let Some(pin) = version
        && pin.split_once('\n').map(|p| p.0) != Some(key)
    {
        return Err(Error::Changed);
    }
    Ok(key)
}

pub fn table_root(key: &str) -> Result<String, Error> {
    rummio_storage::iceberg_root(key)
        .map(str::to_owned)
        .ok_or(Error::Metadata)
}
pub async fn validate_iceberg(store: &Store, bucket: &str, key: &str) -> Result<(), Error> {
    open_metadata(store, bucket, key, &Request::default()).await?;
    Ok(())
}

fn read_error(rejected: &AtomicBool) -> Error {
    if rejected.load(Ordering::Acquire) {
        Error::External
    } else {
        Error::Iceberg
    }
}

async fn open_metadata(
    store: &Store,
    bucket: &str,
    key: &str,
    request: &Request,
) -> Result<(StaticTable, String, Arc<AtomicBool>), Error> {
    let root = table_root(key)?;
    if request.offset > 10_000 {
        return Err(Error::Budget);
    }
    let rejected = Arc::new(AtomicBool::new(false));

    let ident = TableIdent::from_strs(["preview", "table"]).map_err(|_| Error::Format)?;
    let props = store.stat(key).await?;
    let tag = crate::file_version(&props, &Request::default())?;
    let files = io::files(store, bucket, &root, (key.into(), props), rejected.clone());
    let version = format!("{key}\n{tag}");
    if request.version.as_ref().is_some_and(|v| v != &version)
        || request.offset > 0 && request.version.is_none()
    {
        return Err(Error::Changed);
    }
    let table = StaticTable::from_metadata_file(&format!("s3://{bucket}/{key}"), ident, files)
        .await
        .map_err(|_| read_error(&rejected))?;

    let meta = table.metadata();
    if io::key(meta.location().trim_end_matches('/'), bucket, "")
        != Some(root.trim_end_matches('/'))
    {
        return Err(Error::External);
    }
    Ok((table, version, rejected))
}

pub async fn iceberg_file(
    store: &Store,
    bucket: &str,
    key: &str,
    request: Request,
) -> Result<Preview, Error> {
    let (table, version, rejected) = open_metadata(store, bucket, key, &request).await?;
    let changed = || read_error(&rejected);
    let file = key.rsplit('/').next().ok_or(Error::Metadata)?;
    let meta = table.metadata();
    let schema = iceberg::arrow::schema_to_arrow_schema(meta.current_schema())
        .map_err(|_| Error::Iceberg)?;
    let fields = batch::fields(&schema)?;
    let selected = selection(&request, fields.len())?;
    let snapshot = meta.current_snapshot_id();
    let mut details = vec![
        format!(
            "Fixed metadata · {}",
            snapshot
                .map(|id| format!("snapshot {id}"))
                .unwrap_or_else(|| "no snapshot".into())
        ),
        file.to_string(),
    ];
    let spec = meta.default_partition_spec();
    if spec.is_unpartitioned() {
        details.push("Unpartitioned".into());
    }
    for f in spec.fields() {
        details.push(format!("Partition · {} ({})", f.name, f.transform));
    }
    let mut history = meta.snapshots().collect::<Vec<_>>();
    history.sort_unstable_by_key(|s| std::cmp::Reverse(s.timestamp_ms()));
    details.push(format!("{} snapshots", history.len()));
    for s in history.into_iter().take(20) {
        details.push(format!(
            "{} · {}",
            s.snapshot_id(),
            s.summary().operation.as_str()
        ));
    }
    let offset = request.offset;
    let mut rows = vec![];
    if let Some(id) = snapshot {
        let names = selected
            .iter()
            .map(|&i| fields[i].name.as_str())
            .collect::<Vec<_>>();
        let scan = table
            .scan()
            .snapshot_id(id)
            .with_concurrency_limit(1)
            .with_batch_size(Some(ROWS))
            .select(&names)
            .build()
            .map_err(|_| changed())?;
        let mut stream = scan.to_arrow().await.map_err(|_| changed())?;
        let mut skip = offset;
        while let Some(b) = stream.try_next().await.map_err(|_| changed())? {
            if b.get_array_memory_size() > 64 * 1024 * 1024 {
                return Err(Error::Budget);
            }
            if skip >= b.num_rows() {
                skip -= b.num_rows();
                continue;
            }
            let n = (b.num_rows() - skip).min(ROWS + 1 - rows.len());
            let order = names
                .iter()
                .map(|name| b.schema().index_of(name).map_err(|_| Error::Projection))
                .collect::<Result<Vec<_>, _>>()?;
            let projected = b.project(&order).map_err(|_| Error::Projection)?;
            batch::rows(&projected.slice(skip, n), &mut rows)?;
            skip = 0;
            if rows.len() > ROWS {
                break;
            }
        }
    }
    if rows.is_empty() && offset > 0 {
        return Err(Error::Projection);
    }
    let total = offset + rows.len();
    let exact = rows.len() <= ROWS;
    rows.truncate(ROWS);
    Ok(Preview {
        fields,
        selected,
        rows,
        offset,
        total,
        exact,
        version,
        details,
    })
}

#[test]
fn catalog_rejects_a_changed_pointer_or_an_uncommitted_file() {
    let pointer = "s3://bucket/events/metadata/0001.metadata.json";
    let resolve = |pin| catalog_key(pointer, "bucket", "events/", pin);
    assert_eq!(resolve(None).unwrap(), "events/metadata/0001.metadata.json");
    assert!(resolve(Some("events/metadata/0001.metadata.json\netag")).is_ok());
    for pin in [
        "events/metadata/0000.metadata.json\nold",
        "events/metadata/9999.metadata.json\nuncommitted",
    ] {
        assert!(matches!(resolve(Some(pin)), Err(Error::Changed)));
    }
    assert!(matches!(
        catalog_key(pointer, "bucket", "events/metadata/", None),
        Err(Error::External)
    ));
    assert!(table_root("events/metadata/version-hint.text").is_err());
}
