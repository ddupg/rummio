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

pub use rummio_core::Network;
#[derive(Clone, Debug)]
pub struct RegionConfig {
    pub region: Region,
    pub enabled: bool,
    pub network: Network,
    pub custom_endpoint: String,
    pub discover: bool,
}

impl RegionConfig {
    pub fn new(region: Region) -> Self {
        Self {
            region,
            enabled: true,
            network: Network::Public,
            custom_endpoint: String::new(),
            discover: true,
        }
    }

    pub fn endpoint(&self, provider: Provider) -> String {
        self.network
            .default_host(provider, self.region.code())
            .unwrap_or_else(|| self.custom_endpoint.clone())
    }
}

#[derive(Clone, Debug)]
pub struct Bucket {
    pub name: String,
    pub region: Region,
    pub manual: bool,
}
