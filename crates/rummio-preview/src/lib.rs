//! Read-only file and dataset previews.
use serde::Serialize;
use thiserror::Error;

#[cfg(feature = "parquet")]
mod parquet_file;
#[cfg(feature = "parquet")]
pub use parquet_file::parquet;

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
    pub details: Vec<String>,
}
#[derive(Debug, Error)]
pub enum Error {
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
