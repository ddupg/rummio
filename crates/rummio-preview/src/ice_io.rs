//! FileIO backed by the selected account. No URI can create a new client.
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream::BoxStream;
use iceberg::{ErrorKind, Result, io::*};
use rummio_storage::{Store, check_key};
use std::{
    fmt,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

fn denied() -> iceberg::Error {
    iceberg::Error::new(ErrorKind::DataInvalid, "Outside the read-only table scope")
}
fn failed<T>(_: T) -> iceberg::Error {
    iceberg::Error::new(ErrorKind::Unexpected, "Table file read failed")
}

pub(super) fn key<'a>(path: &'a str, bucket: &str, root: &str) -> Option<&'a str> {
    let (scheme, rest) = path.split_once("://")?;
    let (name, key) = rest.split_once('/')?;
    if !matches!(scheme, "s3" | "s3a" | "tos")
        || name != bucket
        || !key.starts_with(root)
        || key.contains(['?', '#', '\\'])
        || key.ends_with('/')
        || check_key(key).is_err()
    {
        return None;
    }
    Some(key)
}

#[derive(Clone)]
struct Scope {
    metadata: (String, rummio_storage::Properties),
    store: Store,
    bucket: String,
    root: String,
    rejected: Arc<AtomicBool>,
}
impl fmt::Debug for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Table files")
    }
}
impl Scope {
    fn path<'a>(&self, path: &'a str) -> Result<&'a str> {
        key(path, &self.bucket, &self.root).ok_or_else(|| {
            self.rejected.store(true, Ordering::Release);
            denied()
        })
    }
    async fn open(&self, path: &str) -> Result<RangeReader> {
        let key = self.path(path)?;
        let props = if key == self.metadata.0 {
            self.metadata.1.clone()
        } else {
            self.store.stat(key).await.map_err(failed)?
        };
        Ok(RangeReader {
            reader: self.store.reader(key, &props).await.map_err(failed)?,
            size: props.size,
        })
    }
}
struct RangeReader {
    reader: opendal::Reader,
    size: u64,
}
#[async_trait]
impl FileRead for RangeReader {
    async fn read(&self, range: Range<u64>) -> Result<Bytes> {
        if range.end > self.size
            || range.start > range.end
            || range.end - range.start > crate::MAX_BYTES
        {
            return Err(denied());
        }
        Ok(self.reader.read(range).await.map_err(failed)?.to_bytes())
    }
}

// An account-bound FileIO must never cross a process boundary.
impl serde::Serialize for Scope {
    fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("Account-bound storage"))
    }
}
impl<'de> serde::Deserialize<'de> for Scope {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> std::result::Result<Self, D::Error> {
        Err(serde::de::Error::custom("Account-bound storage"))
    }
}
#[typetag::serde(name = "rummio")]
#[async_trait]
impl Storage for Scope {
    async fn exists(&self, path: &str) -> Result<bool> {
        match self.store.stat(self.path(path)?).await {
            Ok(_) => Ok(true),
            Err(rummio_storage::Error::NotFound) => Ok(false),
            Err(e) => Err(failed(e)),
        }
    }
    async fn metadata(&self, path: &str) -> Result<FileMetadata> {
        Ok(FileMetadata {
            size: self
                .store
                .stat(self.path(path)?)
                .await
                .map_err(failed)?
                .size,
        })
    }
    async fn read(&self, path: &str) -> Result<Bytes> {
        let file = self.open(path).await?;
        file.read(0..file.size).await
    }
    async fn reader(&self, path: &str) -> Result<Box<dyn FileRead>> {
        Ok(Box::new(self.open(path).await?))
    }
    async fn write(&self, _: &str, _: Bytes) -> Result<()> {
        Err(denied())
    }
    async fn writer(&self, _: &str) -> Result<Box<dyn FileWrite>> {
        Err(denied())
    }
    async fn delete(&self, _: &str) -> Result<()> {
        Err(denied())
    }
    async fn delete_prefix(&self, _: &str) -> Result<()> {
        Err(denied())
    }
    async fn delete_stream(&self, _: BoxStream<'static, String>) -> Result<()> {
        Err(denied())
    }
    fn new_input(&self, path: &str) -> Result<InputFile> {
        self.path(path)?;
        Ok(InputFile::new(Arc::new(self.clone()), path.into()))
    }
    fn new_output(&self, _: &str) -> Result<OutputFile> {
        Err(denied())
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Factory {
    #[serde(skip)]
    scope: Option<Scope>,
}
#[typetag::serde(name = "rummio")]
impl StorageFactory for Factory {
    fn build(&self, _: &StorageConfig) -> Result<Arc<dyn Storage>> {
        Ok(Arc::new(self.scope.clone().ok_or_else(denied)?))
    }
}
pub(super) fn files(
    store: &Store,
    bucket: &str,
    root: &str,
    metadata: (String, rummio_storage::Properties),
    rejected: Arc<AtomicBool>,
) -> FileIO {
    let scope = Scope {
        metadata,
        store: store.clone(),
        bucket: bucket.into(),
        root: root.into(),
        rejected,
    };
    FileIOBuilder::new(Arc::new(Factory { scope: Some(scope) })).build()
}

#[test]
fn every_reference_stays_inside_the_table() {
    for path in [
        "file:///etc/passwd",
        "s3://neighbor/x/data",
        "tos://b/xy/file",
        "s3://b/x/../data",
        "s3://b/x//data",
        "https://b/x/file",
    ] {
        assert!(key(path, "b", "x/").is_none());
    }
    assert_eq!(key("s3://b/x/data/file", "b", "x/"), Some("x/data/file"));
}
