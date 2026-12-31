use crate::browser::Provider;

use gpui_kit::SharedString;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    Preset {
        code: &'static str,
        name: &'static str,
    },
    Code(SharedString),
}

impl Region {
    pub fn code(&self) -> &str {
        match self {
            Self::Preset { code, .. } => code,
            Self::Code(code) => code,
        }
    }

    pub fn name(&self) -> SharedString {
        match self {
            Self::Preset { name, .. } => (*name).into(),
            Self::Code(code) => code.clone(),
        }
    }
}

#[cfg(any(test, feature = "measure"))]
pub const BEIJING: Region = Region::Preset {
    code: "cn-beijing",
    name: "Beijing",
};
#[cfg(test)]
pub const SHANGHAI: Region = Region::Preset {
    code: "cn-shanghai",
    name: "Shanghai",
};
#[cfg(test)]
pub const OREGON: Region = Region::Preset {
    code: "us-west-2",
    name: "Oregon",
};

impl From<&'static rummio_core::RegionHint> for Region {
    fn from(hint: &'static rummio_core::RegionHint) -> Self {
        Self::Preset {
            code: &hint.code,
            name: &hint.name,
        }
    }
}

pub trait ProviderRegions {
    fn resolve(self, code: &str) -> Region;
}

impl ProviderRegions for Provider {
    fn resolve(self, code: &str) -> Region {
        rummio_core::suggested_regions(self)
            .iter()
            .find(|hint| hint.code == code)
            .map(Region::from)
            .unwrap_or_else(|| Region::Code(code.to_owned().into()))
    }
}

#[derive(Clone, Debug)]
pub struct RegionConfig {
    pub region: Region,
    pub enabled: bool,
    pub endpoint: String,
    pub discover: bool,
}

impl RegionConfig {
    pub fn new(provider: Provider, region: Region) -> Self {
        Self {
            endpoint: rummio_core::default_endpoint(provider, region.code()),
            region,
            enabled: true,
            discover: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Bucket {
    pub name: String,
    pub region: Region,
    pub manual: bool,
}
