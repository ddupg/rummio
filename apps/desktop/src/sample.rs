use crate::regions::{BEIJING, OREGON, Region, SHANGHAI};
use std::borrow::Cow;
use std::sync::Arc;
// Standalone example listings for the desktop prototype.
use crate::browser::{AccountId, Location, Provider};

pub struct ListDenied;

pub fn list_buckets(
    id: AccountId,
    _provider: Provider,
) -> Result<Vec<(&'static str, Region)>, ListDenied> {
    match id {
        AccountId::DEV => Ok(vec![("robotics-lab", BEIJING), ("model-weights", SHANGHAI)]),
        AccountId::PRODUCTION => Err(ListDenied),
        AccountId::ARCHIVE => Ok(vec![("research-archive", OREGON)]),
        _ => Ok(vec![]),
    }
}

pub const TRAINING: &str = "datasets/training/";
pub const SNAPSHOTS: &str = "snapshots/2026/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: Cow<'static, str>,
    pub size: Cow<'static, str>,
    pub length: Option<u64>,
    pub modified: Cow<'static, str>,
}

impl Entry {
    pub fn bytes(&self) -> u64 {
        if let Some(size) = self.length {
            return size;
        }
        let Some((amount, unit)) = self.size.split_once(' ') else {
            return 0;
        };
        let scale = match unit {
            "GB" => 1_000_000_000.,
            "MB" => 1_000_000.,
            "KB" => 1_000.,
            _ => 1.,
        };
        (amount.parse::<f64>().expect("sample size") * scale) as u64
    }

    pub fn folder(&self) -> bool {
        self.name.ends_with('/')
    }

    pub fn kind(&self) -> &'static str {
        if self.name.ends_with("metadata.json") {
            return "Iceberg";
        }
        if self.name.ends_with(".lance/") {
            return "Lance";
        }
        if self.folder() {
            return crate::strings::FOLDER;
        }
        match self.name.rsplit('.').next() {
            Some("parquet") => "Parquet",
            Some("lance") => "Lance",
            Some("json") => "JSON",
            Some("csv") => "CSV",
            Some("md") => "Markdown",
            Some("mp4") => "MP4",
            _ => crate::strings::FILE,
        }
    }

    pub fn storage(&self, account: AccountId) -> &'static str {
        if self.folder() || account.0 > AccountId::ARCHIVE.0 {
            "—"
        } else if account == AccountId::ARCHIVE {
            "Standard-IA"
        } else {
            crate::strings::STANDARD
        }
    }
}

const fn dir(name: &'static str) -> Entry {
    file(name, "—", "—")
}

const fn file(name: &'static str, size: &'static str, modified: &'static str) -> Entry {
    Entry {
        name: Cow::Borrowed(name),
        size: Cow::Borrowed(size),
        length: None,
        modified: Cow::Borrowed(modified),
    }
}

const TRAINING_FILES: &[Entry] = &[
    dir("calibration/"),
    dir("episodes/"),
    dir("metadata/"),
    dir("raw/"),
    dir("robot.lance/"),
    dir("videos/"),
    file("actions.parquet", "2.4 GB", "2026-12-22 13:42"),
    file("annotations.json", "156 KB", "2026-12-21 18:59"),
    file("camera_front.mp4", "806 MB", "2026-12-20 14:16"),
    file("episodes.parquet", "100 GB", "2026-12-28 10:33"),
    file("manifest.json", "48 KB", "2026-12-27 15:50"),
    file("README.md", "3 KB", "2026-12-26 11:07"),
    file("split.csv", "128 KB", "2026-12-25 16:24"),
    file("stats.json", "24 KB", "2026-12-24 12:41"),
    file("tasks.parquet", "64 MB", "2026-12-23 17:58"),
    file("timestamps.parquet", "1.2 GB", "2026-12-22 13:15"),
    file("validation.parquet", "12 GB", "2026-12-21 18:32"),
];
const ARCHIVE_FILES: &[Entry] = &[
    dir("checkpoints/"),
    dir("embeddings/"),
    dir("reports/"),
    dir("robot.lance/"),
    file("archive.json", "96 KB", "2026-12-24 12:08"),
    file("episodes.parquet", "97 GB", "2026-12-23 17:25"),
    file("index.csv", "2 MB", "2026-12-22 13:42"),
    file("metrics.parquet", "468 MB", "2026-12-21 18:59"),
    file("sample.mp4", "370 MB", "2026-12-20 14:16"),
    file("tasks.parquet", "52 MB", "2026-12-28 10:33"),
];
const PARTS: &[Entry] = &[
    file("part-0000.parquet", "240 MB", "2026-12-28 10:00"),
    file("part-0001.parquet", "369 MB", "2026-12-27 15:17"),
    file("summary.json", "6 KB", "2026-12-26 11:34"),
];
const VIDEOS: &[Entry] = &[
    file("front.mp4", "960 MB", "2026-12-28 10:00"),
    file("wrist.mp4", "524 MB", "2026-12-27 15:17"),
];

#[derive(Debug, PartialEq)]
pub enum Listing {
    Denied,
    Pending,
    Failed(String),
    Objects(Vec<Arc<Entry>>),
}

pub fn list(loc: &Location) -> Listing {
    if loc.account.0 > AccountId::ARCHIVE.0 {
        return Listing::Pending;
    }
    let prefix = loc.prefix.as_str();
    if (loc.account == AccountId::PRODUCTION
        && loc.bucket == "robotics-lab"
        && prefix.starts_with(TRAINING))
        || prefix.starts_with("private/")
        || prefix.starts_with("restricted/")
    {
        return Listing::Denied;
    }
    let entries = match (loc.bucket.as_str(), prefix) {
        ("robotics-lab", "") => vec![
            dir("datasets/"),
            dir("experiments/"),
            dir("private/"),
            dir("scratch/"),
        ],
        ("robotics-lab", "datasets/") => {
            vec![dir("evaluation/"), dir("training/"), dir("validation/")]
        }
        ("robotics-lab", TRAINING) => TRAINING_FILES.to_vec(),
        ("research-archive", "") => vec![dir("snapshots/"), dir("warehouse/")],
        ("research-archive", "snapshots/") => vec![dir("2025/"), dir("2026/")],
        ("research-archive", SNAPSHOTS) => ARCHIVE_FILES.to_vec(),
        ("production-data", "") => vec![dir("releases/"), dir("restricted/")],
        ("model-weights", "") => vec![dir("checkpoints/"), dir("exports/")],
        (_, p) if p.ends_with("robot.lance/") => {
            vec![dir("_indices/"), dir("_versions/"), dir("data/")]
        }
        (_, p) if p.ends_with("videos/") => VIDEOS.to_vec(),
        (_, "scratch/") => vec![],
        (_, p) if p.contains("//") || p.ends_with("empty/") => vec![],
        _ => PARTS.to_vec(),
    };
    Listing::Objects(entries.into_iter().map(Arc::new).collect())
}

impl From<rummio_core::Object> for Entry {
    fn from(row: rummio_core::Object) -> Self {
        let size = match row.size {
            None => Cow::Borrowed("—"),
            Some(bytes) => {
                let mut n = bytes as f64;
                let mut units = ["B", "KB", "MB", "GB", "TB", "PB"].into_iter();
                let mut unit = units.next().unwrap();
                for next in units {
                    if n < 1000. {
                        break;
                    }
                    n /= 1000.;
                    unit = next;
                }
                Cow::Owned(if unit == "B" {
                    format!("{bytes} B")
                } else {
                    format!("{n:.1} {unit}")
                })
            }
        };
        Self {
            name: row.name.into(),
            size,
            length: row.size,
            modified: row
                .modified
                .map(|s| Cow::Owned(s.chars().take(16).collect::<String>().replace('T', " ")))
                .unwrap_or(Cow::Borrowed("—")),
        }
    }
}
