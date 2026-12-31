use crate::browser::Provider;

use gpui_kit::SharedString;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    Preset {
        code: &'static str,
        name: &'static str,
    },
    Compatible(SharedString),
}

impl Region {
    pub fn code(&self) -> &str {
        match self {
            Self::Preset { code, .. } => code,
            Self::Compatible(code) => code,
        }
    }

    pub fn name(&self) -> SharedString {
        match self {
            Self::Preset { name, .. } => (*name).into(),
            Self::Compatible(code) => code.clone(),
        }
    }
}

const fn region(code: &'static str, name: &'static str) -> Region {
    Region::Preset { code, name }
}
pub const BEIJING: Region = region("cn-beijing", "Beijing");
pub const SHANGHAI: Region = region("cn-shanghai", "Shanghai");
pub const OREGON: Region = region("us-west-2", "Oregon");
pub const VIRGINIA: Region = region("us-east-1", "N. Virginia");

pub trait ProviderRegions {
    fn regions(self) -> &'static [Region];
}
impl ProviderRegions for Provider {
    fn regions(self) -> &'static [Region] {
        const TOS: &[Region] = &[
            BEIJING,
            SHANGHAI,
            region("cn-guangzhou", "Guangzhou"),
            region("ap-southeast-1", "Singapore"),
            region("cn-hongkong", "Hong Kong"),
            region("ap-southeast-3", "Jakarta"),
        ];
        const S3: &[Region] = &[
            OREGON,
            VIRGINIA,
            region("eu-west-1", "Ireland"),
            region("ap-southeast-1", "Singapore"),
            region("us-east-2", "Ohio"),
            region("us-west-1", "N. California"),
            region("af-south-1", "Cape Town"),
            region("ap-east-1", "Hong Kong"),
            region("ap-south-2", "Hyderabad"),
            region("ap-southeast-3", "Jakarta"),
            region("ap-southeast-5", "Malaysia"),
            region("ap-southeast-4", "Melbourne"),
            region("ap-south-1", "Mumbai"),
            region("ap-southeast-6", "New Zealand"),
            region("ap-northeast-3", "Osaka"),
            region("ap-northeast-2", "Seoul"),
            region("ap-southeast-2", "Sydney"),
            region("ap-east-2", "Taipei"),
            region("ap-southeast-7", "Thailand"),
            region("ap-northeast-1", "Tokyo"),
            region("ca-central-1", "Canada Central"),
            region("ca-west-1", "Calgary"),
            region("eu-central-1", "Frankfurt"),
            region("eu-west-2", "London"),
            region("eu-south-1", "Milan"),
            region("eu-west-3", "Paris"),
            region("eu-south-2", "Spain"),
            region("eu-north-1", "Stockholm"),
            region("eu-central-2", "Zurich"),
            region("il-central-1", "Tel Aviv"),
            region("mx-central-1", "Mexico Central"),
            region("me-south-1", "Bahrain"),
            region("me-central-1", "UAE"),
            region("sa-west-1", "Chile"),
            region("sa-east-1", "São Paulo"),
        ];
        match self {
            Self::Tos => TOS,
            Self::S3 => S3,
        }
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
