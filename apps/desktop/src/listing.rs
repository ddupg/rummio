use std::borrow::Cow;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: &'static str,
    pub name: String,
    pub size: Cow<'static, str>,
    pub length: Option<u64>,
    pub modified: Cow<'static, str>,
}

impl Entry {
    pub fn folder(&self) -> bool {
        self.name.ends_with('/')
    }
}

#[derive(Debug, PartialEq)]
pub enum Listing {
    Pending,
    Failed(String),
    Objects(Vec<Arc<Entry>>),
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
            kind: if row.name.ends_with('/') {
                crate::strings::FOLDER
            } else {
                crate::strings::FILE
            },
            name: row.name,
            size,
            length: row.size,
            modified: row
                .modified
                .map(|s| Cow::Owned(s.chars().take(16).collect::<String>().replace('T', " ")))
                .unwrap_or(Cow::Borrowed("—")),
        }
    }
}
