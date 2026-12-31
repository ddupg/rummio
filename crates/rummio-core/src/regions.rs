//! Built-in suggestions and endpoint templates shared by the desktop and storage client.
use crate::Provider;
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
    regions: Vec<RegionHint>,
}

static CATALOG: LazyLock<HashMap<Provider, Defaults>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../regions.json")).expect("valid bundled region catalog")
});

pub fn suggested_regions(provider: Provider) -> &'static [RegionHint] {
    &CATALOG[&provider].regions
}

pub fn default_endpoint(provider: Provider, code: &str) -> String {
    let defaults = &CATALOG[&provider];
    defaults
        .regions
        .iter()
        .find(|r| r.code == code)
        .and_then(|r| r.endpoint.clone())
        .unwrap_or_else(|| defaults.endpoint_template.replace("{region}", code))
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
                let host = default_endpoint(provider, &hint.code);
                https_endpoint(&host).unwrap();
            }
        }
        for (provider, expected) in [
            (Provider::Tos, "tos-test-1.volces.com"),
            (Provider::S3, "s3.test-1.amazonaws.com"),
        ] {
            assert_eq!(default_endpoint(provider, "test-1"), expected);
        }
    }
}
