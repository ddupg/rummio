use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Format {
    Lance,
    LanceFile,
    Parquet,
    Iceberg,
}

impl Format {
    pub fn hint(key: &str) -> Option<Self> {
        if key.ends_with("metadata.json") {
            return Some(Self::Iceberg);
        }
        let ext = key.strip_suffix('/').unwrap_or(key).rsplit_once('.')?.1;
        if ext.eq_ignore_ascii_case("lance") {
            Some(if key.ends_with('/') {
                Self::Lance
            } else {
                Self::LanceFile
            })
        } else if !key.ends_with('/') && ext.eq_ignore_ascii_case("parquet") {
            Some(Self::Parquet)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lance | Self::LanceFile => "Lance",
            Self::Parquet => "Parquet",
            Self::Iceberg => "Iceberg",
        }
    }

    pub fn available(self) -> bool {
        match self {
            Self::Lance | Self::LanceFile => cfg!(feature = "lance"),
            Self::Parquet => cfg!(feature = "parquet"),
            Self::Iceberg => cfg!(feature = "iceberg"),
        }
    }

    pub fn root(self, key: &str) -> Option<&str> {
        rummio_storage::check_key(key).ok()?;
        match self {
            Self::Lance if key.ends_with('/') => Some(key),
            Self::Parquet | Self::LanceFile if !key.is_empty() && !key.ends_with('/') => Some(key),
            Self::Iceberg => rummio_storage::iceberg_root(key),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detection {
    Identified(Format),
    IcebergMetadata(String),
    ChooseMetadata,
    Unknown,
}
