//! Namespace resolution is authoritative, including staged manifests.
use super::{ROOT, bridge, scan};
use crate::{Error, Preview, Request};
use lance::dataset::builder::DatasetBuilder;
use lance_io::object_store::ObjectStore;
use lance_namespace::{
    LanceNamespace,
    models::{DescribeTableVersionRequest, ListTableVersionsRequest, TableVersion},
};
use lance_table::{
    format::{IndexMetadata, Manifest, Transaction},
    io::commit::{
        CommitError, CommitHandler, ManifestLocation, ManifestNamingScheme, ManifestWriter,
    },
};
use object_store::path::Path;
use rummio_storage::{Store, check_key};
use std::sync::Arc;

pub async fn managed_dataset(
    store: &Store,
    root: &str,
    namespace: &dyn LanceNamespace,
    id: Vec<String>,
    mut request: Request,
) -> Result<Preview, Error> {
    if id.is_empty() || id.iter().any(|s| s.is_empty()) || root.is_empty() || !root.ends_with('/') {
        return Err(Error::Namespace);
    }
    let value = if let Some(v) = &request.version {
        let version = v.parse().map_err(|_| Error::Changed)?;
        let response = namespace
            .describe_table_version(DescribeTableVersionRequest {
                id: Some(id),
                version: Some(version),
                ..Default::default()
            })
            .await
            .map_err(|_| Error::Namespace)?;
        if response.version.version != version {
            return Err(Error::Changed);
        }
        *response.version
    } else {
        if request.offset != 0 {
            return Err(Error::Changed);
        }
        namespace
            .list_table_versions(ListTableVersionsRequest {
                id: Some(id),
                descending: Some(true),
                limit: Some(1),
                ..Default::default()
            })
            .await
            .map_err(|_| Error::Namespace)?
            .versions
            .into_iter()
            .next()
            .ok_or(Error::Namespace)?
    };
    let location = resolve(root, value)?;
    request.version = Some(location.version.to_string());
    let builder = DatasetBuilder::from_uri(ROOT).with_commit_handler(Arc::new(Pinned(location)));
    let mut p = scan(bridge(store, root)?, builder, request).await?;
    p.details[0] = format!("Namespace · {}", p.details[0]);
    Ok(p)
}
fn resolve(root: &str, value: TableVersion) -> Result<ManifestLocation, Error> {
    let path = value
        .manifest_path
        .strip_prefix(root)
        .filter(|p| p.starts_with("_versions/"))
        .ok_or(Error::External)?;
    check_key(path)?;
    let path = Path::parse(path).map_err(|_| Error::External)?;
    let naming_scheme =
        ManifestNamingScheme::detect_scheme_staging(path.filename().ok_or(Error::Namespace)?);
    Ok(ManifestLocation {
        version: u64::try_from(value.version).map_err(|_| Error::Namespace)?,
        path,
        size: None,
        naming_scheme,
        e_tag: value.e_tag,
        identity: None,
        last_modified: None,
    })
}

#[derive(Debug)]
struct Pinned(ManifestLocation);
#[async_trait::async_trait]
impl CommitHandler for Pinned {
    async fn resolve_latest_location(
        &self,
        _: &Path,
        _: &ObjectStore,
    ) -> lance_core::Result<ManifestLocation> {
        Ok(self.0.clone())
    }
    async fn resolve_version_location(
        &self,
        _: &Path,
        version: u64,
        _: &dyn object_store::ObjectStore,
    ) -> lance_core::Result<ManifestLocation> {
        if version != self.0.version {
            return Err(lance_core::Error::invalid_input("Unexpected version"));
        }
        Ok(self.0.clone())
    }
    async fn commit(
        &self,
        _: &mut Manifest,
        _: Option<Vec<IndexMetadata>>,
        _: &Path,
        _: &ObjectStore,
        _: ManifestWriter,
        _: ManifestNamingScheme,
        _: Option<Transaction>,
    ) -> Result<ManifestLocation, CommitError> {
        Err(lance_core::Error::not_supported("Read-only namespace").into())
    }
}
#[test]
fn namespace_cannot_redirect_reads() {
    for path in [
        "other/_versions/1.manifest",
        "data/_versions/../outside",
        "data/foreign/data",
        "data2/_versions/2.manifest",
    ] {
        assert!(resolve("data/", TableVersion::new(1, path.into())).is_err());
    }
    assert_eq!(
        resolve(
            "data/",
            TableVersion::new(2, "data/_versions/2.manifest-staging".into())
        )
        .unwrap()
        .path
        .as_ref(),
        "_versions/2.manifest-staging"
    );
}
