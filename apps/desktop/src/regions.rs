use crate::browser::Provider;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Region {
    pub code: &'static str,
    pub name: &'static str,
}

const fn region(code: &'static str, name: &'static str) -> Region {
    Region { code, name }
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
        ];
        const S3: &[Region] = &[
            OREGON,
            VIRGINIA,
            region("eu-west-1", "Ireland"),
            region("ap-southeast-1", "Singapore"),
        ];
        match self {
            Self::Tos => TOS,
            Self::S3 => S3,
        }
    }
}

pub use rummio_core::Network;
pub trait NetworkEndpoint {
    fn endpoint(self, provider: Provider, region: Region) -> Option<String>;
}
impl NetworkEndpoint for Network {
    fn endpoint(self, provider: Provider, region: Region) -> Option<String> {
        let code = region.code;
        match (provider, self) {
            (Provider::Tos, Self::Public) => Some(format!("tos-{code}.volces.com")),
            (Provider::Tos, Self::Private) => Some(format!("tos-{code}.ivolces.com")),
            (Provider::S3, Self::Public) => Some(format!("s3.{code}.amazonaws.com")),
            _ => None,
        }
    }
}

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
            .endpoint(provider, self.region)
            .unwrap_or_else(|| self.custom_endpoint.clone())
    }
}

#[derive(Clone, Debug)]
pub struct Bucket {
    pub name: String,
    pub region: Region,
    pub manual: bool,
}
