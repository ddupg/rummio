use crate::{Error, Preview, ROWS, Request, selection};
use {arrow59 as arrays, cast59 as cast, schema59 as types};
mod batch {
    include!("batch.rs");
}

use futures_util::TryStreamExt;
use lance::{dataset::builder::DatasetBuilder, index::DatasetIndexExt, session::Session};
use lance_core::cache::LanceCache;
use lance_encoding::decoder::DecoderPlugins;
use lance_file::{
    reader::{FileReader, FileReaderOptions, FilterExpression},
    versions::reader_projection_from_column_names,
};
use lance_io::{
    object_store::{ObjectStore, ObjectStoreParams, ObjectStoreProvider, ObjectStoreRegistry},
    scheduler::{ScanScheduler, SchedulerConfig},
    utils::CachedFileSize,
};
use object_store::{path::Path, prefix::PrefixStore};
use object_store_opendal::OpendalStore;
use rummio_storage::{Store, check_key};
use std::sync::Arc;
use url::Url;

const ROOT: &str = "memory://rummio/";
const BUFFER: u64 = 16 * 1024 * 1024;

fn bridge(store: &Store, prefix: &str) -> Result<ObjectStore, Error> {
    check_key(prefix)?;
    let root = Path::parse(prefix).map_err(|_| Error::External)?;
    let mut scoped = ObjectStore::memory().with_block_size(65536);
    scoped.inner = Arc::new(PrefixStore::new(
        OpendalStore::new(store.read_only_operator()),
        root,
    ));
    scoped.list_is_lexically_ordered = false;
    Ok(scoped)
}

// Only the selected table is visible. No providers for local files, other
// buckets or ambient cloud credentials are registered in this session.
#[derive(Debug)]
struct Scoped(ObjectStore);
#[async_trait::async_trait]
impl ObjectStoreProvider for Scoped {
    async fn new_store(&self, base: Url, _: &ObjectStoreParams) -> lance_core::Result<ObjectStore> {
        if base.as_str() != ROOT {
            return Err(lance_core::Error::invalid_input("Unbound table root"));
        }
        Ok(self.0.clone())
    }
}

fn page(
    schema: types::Schema,
    total: usize,
    request: &Request,
    version: String,
    details: Vec<String>,
) -> Result<Preview, Error> {
    let fields = batch::fields(&schema)?;
    let selected = selection(request, fields.len())?;
    if request.offset > total || request.offset > i64::MAX as usize {
        return Err(Error::Projection);
    }
    Ok(Preview {
        fields,
        selected,
        version,
        rows: vec![],
        offset: request.offset,
        total,
        exact: true,
        details,
    })
}
fn finish(p: Preview) -> Result<Preview, Error> {
    if p.rows.len() != ROWS.min(p.total - p.offset) {
        return Err(Error::Format);
    }
    Ok(p)
}

pub async fn physical(store: &Store, key: &str, request: Request) -> Result<Preview, Error> {
    let props = store.stat(key).await?;
    let version = crate::file_version(&props, &request)?;
    let reader = open_file(store, key, props.size).await?;
    let mut p = page(
        reader.schema().as_ref().into(),
        reader.num_rows() as usize,
        &request,
        version,
        vec![format!(
            "Physical file · {:?} · deletions not applied",
            reader.version()
        )],
    )?;
    if p.offset < p.total {
        let names = p
            .selected
            .iter()
            .map(|&i| p.fields[i].name.as_str())
            .collect::<Vec<_>>();
        let projection =
            reader_projection_from_column_names(reader.version(), reader.schema(), &names)
                .map_err(|_| Error::Projection)?;
        let mut stream = reader
            .read_stream_projected(
                (p.offset..(p.offset + ROWS).min(p.total)).into(),
                ROWS as u32,
                1,
                projection,
                FilterExpression::no_filter(),
            )
            .await
            .map_err(|_| Error::Format)?;
        while let Some(b) = stream.try_next().await.map_err(|_| Error::Format)? {
            batch::rows(&b, &mut p.rows)?;
        }
    }
    if crate::file_version(&store.stat(key).await?, &request)? != p.version {
        return Err(Error::Changed);
    }
    finish(p)
}

pub async fn validate_physical(
    store: &Store,
    key: &str,
    props: &rummio_storage::Properties,
) -> Result<(), Error> {
    open_file(store, key, props.size).await?;
    if store.stat(key).await? != *props {
        return Err(Error::Changed);
    }
    Ok(())
}

async fn open_file(store: &Store, key: &str, size: u64) -> Result<FileReader, Error> {
    let path = Path::parse(key).map_err(|_| Error::External)?;
    let scheduler = ScanScheduler::new(Arc::new(bridge(store, "")?), SchedulerConfig::new(BUFFER));
    let file = scheduler
        .open_file(&path, &CachedFileSize::new(size))
        .await
        .map_err(|_| Error::Format)?;
    let reader = FileReader::try_open(
        file,
        None,
        Arc::new(DecoderPlugins::default()),
        &LanceCache::no_cache(),
        FileReaderOptions {
            batch_size_bytes: Some(BUFFER),
            ..Default::default()
        },
    )
    .await
    .map_err(|_| Error::Format)?;
    Ok(reader)
}

pub async fn validate_dataset(store: &Store, root: &str, manifest: &str) -> Result<(), Error> {
    use lance_table::io::commit::ManifestNamingScheme;
    let version = ManifestNamingScheme::detect_scheme(manifest)
        .and_then(|scheme| scheme.parse_version(manifest))
        .ok_or(Error::Namespace)?;
    let request = Request {
        version: Some(version.to_string()),
        ..Default::default()
    };
    open_dataset(
        bridge(store, root)?,
        DatasetBuilder::from_uri(ROOT),
        &request,
    )
    .await?;
    Ok(())
}

pub async fn dataset(store: &Store, root: &str, request: Request) -> Result<Preview, Error> {
    if root.is_empty() || !root.ends_with('/') {
        return Err(Error::External);
    }
    scan(
        bridge(store, root)?,
        DatasetBuilder::from_uri(ROOT),
        request,
    )
    .await
}
async fn scan(
    scoped: ObjectStore,
    builder: DatasetBuilder,
    request: Request,
) -> Result<Preview, Error> {
    let ds = open_dataset(scoped, builder, &request).await?;
    let version = ds.version_id().to_string();
    let total = ds.count_rows(None).await.map_err(|_| Error::Format)?;
    let frags = &ds.manifest().fragments;
    let mut details = vec![format!(
        "Dataset · v{version} · {} {}",
        frags.len(),
        if frags.len() == 1 {
            "fragment"
        } else {
            "fragments"
        }
    )];
    match ds.load_indices().await {
        Ok(indices) if indices.is_empty() => details.push("No indexes".into()),
        Ok(indices) => {
            for index in indices.iter() {
                let coverage = index
                    .fragment_bitmap
                    .as_ref()
                    .map(|bits| {
                        let count = frags
                            .iter()
                            .filter(|f| u32::try_from(f.id).is_ok_and(|id| bits.contains(id)))
                            .count();
                        format!("{count}/{} fragments", frags.len())
                    })
                    .unwrap_or_else(|| "coverage unknown".into());
                details.push(format!("{} · {coverage}", index.name));
            }
        }
        Err(_) => details.push("Indexes unknown".into()),
    }
    let mut p = page(ds.schema().into(), total, &request, version, details)?;
    if p.offset < p.total {
        let names = p
            .selected
            .iter()
            .map(|&i| p.fields[i].name.as_str())
            .collect::<Vec<_>>();
        let mut scan = ds.scan();
        scan.project(&names)
            .map_err(|_| Error::Projection)?
            .limit(Some(ROWS as i64), Some(p.offset as i64))
            .map_err(|_| Error::Projection)?
            .batch_size(ROWS)
            .batch_size_bytes(BUFFER)
            .io_buffer_size(BUFFER)
            .batch_readahead(1)
            .fragment_readahead(1);
        let mut stream = scan.try_into_stream().await.map_err(|_| Error::Format)?;
        while let Some(b) = stream.try_next().await.map_err(|_| Error::Format)? {
            batch::rows(&b, &mut p.rows)?;
        }
    }
    finish(p)
}

async fn open_dataset(
    scoped: ObjectStore,
    builder: DatasetBuilder,
    request: &Request,
) -> Result<lance::Dataset, Error> {
    let registry = ObjectStoreRegistry::empty();
    registry.insert("memory", Arc::new(Scoped(scoped)));
    let session = Session::new(4 * 1024 * 1024, 8 * 1024 * 1024, Arc::new(registry));
    let mut builder = builder.with_session(Arc::new(session));
    if let Some(v) = &request.version {
        builder = builder.with_version(v.parse().map_err(|_| Error::Changed)?);
    } else if request.offset != 0 {
        return Err(Error::Changed);
    }
    let ds = builder.load().await.map_err(|_| Error::Namespace)?;
    if !ds.manifest().base_paths.is_empty() {
        return Err(Error::External);
    }
    let version = ds.version_id().to_string();
    if request.version.as_ref().is_some_and(|v| v != &version) {
        return Err(Error::Changed);
    }
    Ok(ds)
}

#[path = "managed.rs"]
mod managed;
pub use managed::managed_dataset;

#[cfg(test)]
#[tokio::test]
async fn pages_pin_visible_rows_across_commits() {
    use arrays::{Array, Int32Array, RecordBatch, RecordBatchIterator};
    use lance::Dataset;
    let records = |range| {
        let batch = RecordBatch::try_from_iter([(
            "id",
            Arc::new(Int32Array::from_iter_values(range)) as Arc<dyn Array>,
        )])
        .unwrap();
        let schema = batch.schema();
        RecordBatchIterator::new(vec![Ok(batch)], schema)
    };
    let mut writer = Dataset::write(records(0..120), ROOT, None).await.unwrap();
    writer.delete("id = 3").await.unwrap();
    let store = writer.object_store(None).await.unwrap();
    // The built-in memory provider includes the host in the stored key.
    let mut scoped = ObjectStore::memory();
    scoped.inner = Arc::new(PrefixStore::new(store.inner.clone(), "rummio"));
    let read = |req| scan(scoped.clone(), DatasetBuilder::from_uri(ROOT), req);
    let first = read(Request::default()).await.unwrap();
    assert_eq!(first.total, 119);
    assert_eq!(first.rows[3][0], "4");
    writer.append(records(120..130), None).await.unwrap();
    let next = read(Request {
        version: Some(first.version),
        offset: 100,
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(next.rows.len(), 19);
    assert_eq!(next.rows[0][0], "101");
    assert_eq!(read(Request::default()).await.unwrap().total, 129);
    assert!(matches!(
        read(Request {
            offset: 100,
            ..Default::default()
        })
        .await,
        Err(Error::Changed)
    ));
}
