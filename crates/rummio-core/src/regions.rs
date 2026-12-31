//! Built-in suggestions and endpoint templates shared by the desktop and storage client.
use crate::{Network, Provider};
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionHint {
    pub code: String,
    pub name: String,
    endpoint: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    endpoint_template: String,
    legacy_private_template: Option<String>,
    regions: Vec<RegionHint>,
}

static CATALOG: LazyLock<HashMap<Provider, Defaults>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../regions.json")).expect("valid bundled region catalog")
});

pub fn suggested_regions(provider: Provider) -> &'static [RegionHint] {
    &CATALOG[&provider].regions
}

impl Network {
    pub fn default_host(self, provider: Provider, code: &str) -> Option<String> {
        let defaults = &CATALOG[&provider];
        match self {
            Self::Public => {
                let host = defaults
                    .regions
                    .iter()
                    .find(|r| r.code == code)
                    .and_then(|r| r.endpoint.clone())
                    .unwrap_or_else(|| defaults.endpoint_template.replace("{region}", code));
                Some(host)
            }
            // Only accounts saved by earlier versions use private network mode.
            Self::Private => defaults
                .legacy_private_template
                .as_ref()
                .map(|template| template.replace("{region}", code)),
            Self::Custom => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{https_endpoint, valid_region_code};

    #[test]
    fn bundled_regions_and_generated_endpoints_are_valid() {
        for provider in [Provider::Tos, Provider::S3] {
            let mut seen = std::collections::HashSet::new();
            assert!(!suggested_regions(provider).is_empty());
            for hint in suggested_regions(provider) {
                assert!(seen.insert(&hint.code));
                assert!(valid_region_code(&hint.code, false));
                assert!(!hint.name.trim().is_empty());
                let host = Network::Public.default_host(provider, &hint.code).unwrap();
                https_endpoint(&host).unwrap();
            }
        }
        for (provider, network, expected) in [
            (Provider::Tos, Network::Public, "tos-test-1.volces.com"),
            (Provider::Tos, Network::Private, "tos-test-1.ivolces.com"),
            (Provider::S3, Network::Public, "s3.test-1.amazonaws.com"),
        ] {
            assert_eq!(network.default_host(provider, "test-1").unwrap(), expected);
        }
    }
}
