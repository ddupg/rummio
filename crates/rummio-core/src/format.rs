use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Format {
    Lance,
    LanceFile,
    Parquet,
    Iceberg,
}

impl Format {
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

impl Detection {
    pub fn format(&self) -> Option<Format> {
        match self {
            Self::Identified(format) => Some(*format),
            Self::IcebergMetadata(_) => Some(Format::Iceberg),
            Self::ChooseMetadata | Self::Unknown => None,
        }
    }
}
