//! Read-only file and dataset previews.
use serde::Serialize;
use thiserror::Error;

#[cfg(feature = "parquet")]
mod parquet_file;
#[cfg(feature = "parquet")]
pub use parquet_file::{parquet, validate_parquet};

pub const ROWS: usize = 100;
pub const COLUMNS: usize = 3;
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
#[derive(Default, Clone)]
pub struct Request {
    pub columns: Vec<usize>,
    pub offset: usize,
    pub version: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Field {
    pub name: String,
    pub kind: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct Preview {
    pub fields: Vec<Field>,
    pub selected: Vec<usize>,
    pub version: String,
    pub rows: Vec<Vec<String>>,
    pub offset: usize,
    pub total: usize,
    pub exact: bool,
    pub details: Vec<String>,
}
#[derive(Debug, Error)]
pub enum Error {
    #[error("Choose a metadata.json file in the table's metadata directory.")]
    Metadata,
    #[error("The catalog did not return a readable metadata location.")]
    Catalog,
    #[error(
        "Cannot safely read this Iceberg snapshot. Check its files, delete support and encoding."
    )]
    Iceberg,
    #[error("This dataset references storage outside the selected table.")]
    External,
    #[error(
        "No readable Lance version here. For managed tables, provide the source namespace and table ID."
    )]
    Namespace,
    #[error(transparent)]
    Storage(#[from] rummio_storage::Error),
    #[error("This file is invalid or uses an unsupported encoding.")]
    Format,
    #[error("The object changed. Reopen the preview.")]
    Changed,
    #[error("The preview would exceed the read or decode limit.")]
    Budget,
    #[error("Choose up to three distinct columns and a valid page.")]
    Projection,
}
pub fn selection(request: &Request, width: usize) -> Result<Vec<usize>, Error> {
    let mut cols = request.columns.clone();
    if cols.is_empty() {
        cols.extend(0..width.min(COLUMNS));
    }
    cols.sort_unstable();
    if cols.is_empty()
        || cols.len() > COLUMNS
        || cols.windows(2).any(|v| v[0] == v[1])
        || cols.iter().any(|&c| c >= width)
    {
        return Err(Error::Projection);
    }
    Ok(cols)
}

#[cfg(feature = "lance")]
mod lance_table;
#[cfg(feature = "lance")]
pub use lance_table::{dataset, managed_dataset, physical, validate_dataset, validate_physical};

#[cfg(any(feature = "iceberg", feature = "lance", feature = "parquet"))]
fn file_version(props: &rummio_storage::Properties, request: &Request) -> Result<String, Error> {
    let version = props
        .version
        .clone()
        .filter(|v| v != "null" && !v.is_empty())
        .or_else(|| props.etag.clone())
        .ok_or(Error::Changed)?;
    if request.version.as_ref().is_some_and(|v| *v != version)
        || request.offset > 0 && request.version.is_none()
    {
        return Err(Error::Changed);
    }
    Ok(version)
}

#[cfg(feature = "iceberg")]
mod ice;
#[cfg(feature = "iceberg")]
pub use ice::{iceberg_catalog, iceberg_file, table_root, validate_iceberg};
