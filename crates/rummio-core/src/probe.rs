use super::{Client, Detection, Error, Format, Meter, Store, check_key, preview};
use std::time::Duration;

// A probe only opens metadata. Reading rows requires a separate preview.
const PROBE_BYTES: u64 = 4 * 1024 * 1024;

impl Client {
    pub async fn detect(
        &self,
        source: super::Source,
        key: &str,
        meter: Meter,
    ) -> Result<Detection, Error> {
        check_key(key)?;
        if key.is_empty() {
            return Err(Error::Missing);
        }
        let _permit = self.permits.acquire().await.map_err(|_| Error::Stopped)?;
        let bucket = source.bucket.clone();
        let store = self
            .store(source, meter.clone().capped(PROBE_BYTES))
            .await?;
        let result = tokio::time::timeout(Duration::from_secs(15), async {
            if key.ends_with('/') {
                folder(&store, &bucket, key).await
            } else {
                file(&store, &bucket, key).await
            }
        })
        .await
        .map_err(|_| rummio_storage::Error::Timeout)?;
        meter.first_batch();
        if meter.usage().bytes > PROBE_BYTES {
            return Err(Error::Budget);
        }
        result
    }
}

pub(super) async fn binary_format(store: &Store, key: &str) -> Result<Option<Format>, Error> {
    let props = store.stat(key).await?;
    if props.size < 12 {
        return Ok(None);
    }
    let tail = store
        .reader(key, &props)
        .await?
        .read(props.size - 8..props.size)
        .await
        .map_err(rummio_storage::Error::from)?
        .to_bytes();
    match tail.as_ref() {
        [a, b, c, d, b'P', b'A', b'R', b'1'] => {
            let footer = parquet_footer([*a, *b, *c, *d], props.size)?;
            preview::validate_parquet(store, key, &props, footer).await?;
            Ok(Some(Format::Parquet))
        }
        #[cfg(feature = "lance")]
        [.., b'L', b'A', b'N', b'C'] => {
            preview::validate_physical(store, key, &props).await?;
            Ok(Some(Format::LanceFile))
        }
        _ => Ok(None),
    }
}

async fn file(store: &Store, _bucket: &str, key: &str) -> Result<Detection, Error> {
    if let Some(format) = binary_format(store, key).await? {
        return Ok(Detection::Identified(format));
    }
    #[cfg(feature = "iceberg")]
    if Format::Iceberg.root(key).is_some() {
        preview::validate_iceberg(store, _bucket, key).await?;
        return Ok(Detection::Identified(Format::Iceberg));
    }
    Ok(Detection::Unknown)
}

async fn folder(_store: &Store, _bucket: &str, _root: &str) -> Result<Detection, Error> {
    #[cfg(feature = "lance")]
    {
        let mut pages = _store.list(&format!("{_root}_versions/")).await?;
        let entries = pages.next(256).await?;
        if let Some(manifest) = entries.iter().find(|e| {
            e.name
                .strip_suffix(".manifest")
                .is_some_and(|s| s.parse::<u64>().is_ok())
        }) {
            preview::validate_dataset(_store, _root, &manifest.name).await?;
            return Ok(Detection::Identified(Format::Lance));
        }
        if !pages.finished() {
            return Err(Error::Budget);
        }
    }
    #[cfg(feature = "iceberg")]
    {
        let prefix = format!("{_root}metadata/");
        let mut pages = _store.list(&prefix).await?;
        let entries = pages.next(256).await?;
        let result = metadata_candidate(
            &prefix,
            entries.iter().map(|e| e.name.as_str()),
            pages.finished(),
        );
        if let Detection::IcebergMetadata(key) = &result {
            preview::validate_iceberg(_store, _bucket, key).await?;
        }
        Ok(result)
    }
    #[cfg(not(feature = "iceberg"))]
    Ok(Detection::Unknown)
}

#[cfg(feature = "iceberg")]
fn metadata_candidate<'a>(
    prefix: &str,
    names: impl Iterator<Item = &'a str>,
    complete: bool,
) -> Detection {
    let mut files = names.filter(|name| name.ends_with("metadata.json"));
    // Only a complete listing can establish that the metadata file is unique.
    match (complete, files.next(), files.next()) {
        (true, None, _) => Detection::Unknown,
        (true, Some(file), None) => Detection::IcebergMetadata(format!("{prefix}{file}")),
        _ => Detection::ChooseMetadata,
    }
}

#[cfg(all(test, feature = "iceberg"))]
#[test]
fn never_select_an_iceberg_snapshot_by_name_or_listing_order() {
    let detect = |files: &[&str], complete| {
        metadata_candidate("table/metadata/", files.iter().copied(), complete)
    };
    assert_eq!(detect(&["version-hint.text"], true), Detection::Unknown);
    assert_eq!(
        detect(&["v1.metadata.json", "a.avro"], true),
        Detection::IcebergMetadata("table/metadata/v1.metadata.json".into())
    );
    assert_eq!(
        detect(&["v1.metadata.json"], false),
        Detection::ChooseMetadata
    );
    assert_eq!(
        detect(&["v9.metadata.json", "v10.metadata.json"], true),
        Detection::ChooseMetadata
    );
}

fn parquet_footer(length: [u8; 4], size: u64) -> Result<usize, Error> {
    let len = u32::from_le_bytes(length) as u64;
    if len == 0 || len + 12 > size {
        return Err(preview::Error::Format.into());
    }
    // The version-pinned reader also fetches the signature and eight-byte trailer.
    if len + 20 > PROBE_BYTES {
        return Err(Error::Budget);
    }
    Ok((len + 8) as usize)
}

#[test]
fn parquet_probe_bounds_footer_before_requesting_it() {
    assert_eq!(parquet_footer(80u32.to_le_bytes(), 92).unwrap(), 88);
    assert!(parquet_footer(0u32.to_le_bytes(), 100).is_err());
    assert!(parquet_footer(81u32.to_le_bytes(), 92).is_err());
    assert!(matches!(
        parquet_footer(u32::MAX.to_le_bytes(), u64::MAX),
        Err(Error::Budget)
    ));
}
