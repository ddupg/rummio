use super::{Credentials, Error, Provider, http_client, https_endpoint};
use reqsign_core::{Context, Signer};
use reqsign_crypto_rustcrypto::RustCryptoProvider;
use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct RemoteBucket {
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(default, rename = "Location", alias = "BucketRegion")]
    pub region: String,
}
#[derive(Deserialize)]
struct Tos {
    #[serde(rename = "Buckets")]
    buckets: Vec<RemoteBucket>,
}
#[derive(Deserialize)]
struct S3 {
    #[serde(rename = "Buckets")]
    buckets: BucketList,
    #[serde(rename = "ContinuationToken")]
    token: Option<String>,
}
#[derive(Deserialize)]
struct BucketList {
    #[serde(rename = "Bucket", default)]
    items: Vec<RemoteBucket>,
}

fn parse(provider: Provider, bytes: &[u8]) -> Result<(Vec<RemoteBucket>, Option<String>), Error> {
    match provider {
        Provider::Tos => serde_json::from_slice::<Tos>(bytes)
            .map(|v| (v.buckets, None))
            .map_err(|_| Error::Discovery),
        Provider::S3 => quick_xml::de::from_reader::<_, S3>(bytes)
            .map(|v| (v.buckets.items, v.token.filter(|s| !s.is_empty())))
            .map_err(|_| Error::Discovery),
    }
}

async fn request(
    provider: Provider,
    region: &str,
    endpoint: &str,
    cred: &Credentials,
    token: Option<&str>,
) -> Result<http::request::Parts, Error> {
    cred.validate()?;
    let mut url = url::Url::parse(&https_endpoint(endpoint)?).map_err(|_| Error::Endpoint)?;
    if provider == Provider::S3 {
        url.query_pairs_mut().append_pair("max-buckets", "1000");
        if let Some(token) = token {
            url.query_pairs_mut()
                .append_pair("continuation-token", token);
        }
    }
    let (mut parts, ()) = http::Request::get(url.as_str())
        .body(())
        .map_err(|_| Error::Endpoint)?
        .into_parts();
    let cx = Context::new().with_crypto(RustCryptoProvider::new());
    match provider {
        Provider::Tos => {
            use reqsign_volcengine_tos::{RequestSigner, StaticCredentialProvider};
            let mut auth = StaticCredentialProvider::new(&cred.access_key, &cred.secret_key);
            if !cred.token.is_empty() {
                auth = auth.with_security_token(&cred.token);
            }
            Signer::new(cx, auth, RequestSigner::new(region))
                .sign(&mut parts, None)
                .await
        }
        Provider::S3 => {
            use reqsign_aws_v4::{RequestSigner, StaticCredentialProvider};
            let mut auth = StaticCredentialProvider::new(&cred.access_key, &cred.secret_key);
            if !cred.token.is_empty() {
                auth = auth.with_session_token(&cred.token);
            }
            Signer::new(cx, auth, RequestSigner::new("s3", region))
                .sign(&mut parts, None)
                .await
        }
    }
    .map_err(|_| Error::Credentials)?;
    Ok(parts)
}

// Some S3-compatible services omit region metadata in ListBuckets.
pub async fn discover(
    provider: Provider,
    region: &str,
    endpoint: &str,
    cred: &Credentials,
) -> Result<Vec<RemoteBucket>, Error> {
    let client = http_client()?;
    let mut token = None::<String>;
    let mut buckets = vec![];
    let mut remaining = 16 * 1024 * 1024usize;
    for _ in 0..100 {
        let parts = request(provider, region, endpoint, cred, token.as_deref()).await?;
        let mut response = client
            .get(parts.uri.to_string())
            .headers(parts.headers)
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        match response.status().as_u16() {
            200 => {}
            401 | 403 => return Err(Error::Denied),
            _ => return Err(Error::Transport),
        }
        let mut page = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Transport)? {
            remaining = remaining.checked_sub(chunk.len()).ok_or(Error::Discovery)?;
            page.extend_from_slice(&chunk);
        }
        let (items, next) = parse(provider, &page)?;
        buckets.extend(items);
        if next.is_none() {
            return Ok(buckets);
        }
        if next == token {
            return Err(Error::Discovery);
        }
        token = next;
    }
    Err(Error::Discovery)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn discovery_uses_one_account_endpoint_and_preserves_continuation() {
        let creds = Credentials::new("fixture".into(), "sample".into(), "session".into()).unwrap();
        for provider in [Provider::Tos, Provider::S3] {
            let parts = request(
                provider,
                "test-region",
                "example.invalid",
                &creds,
                Some("next/+=%"),
            )
            .await
            .unwrap();
            assert!(parts.headers.contains_key("authorization"));
            assert_eq!(parts.uri.host(), Some("example.invalid"));
            assert_eq!(parts.uri.path(), "/");
            if provider == Provider::S3 {
                assert!(
                    parts.headers["authorization"]
                        .to_str()
                        .unwrap()
                        .contains("/test-region/s3/aws4_request")
                );
                let url = url::Url::parse(&parts.uri.to_string()).unwrap();
                assert!(
                    url.query_pairs()
                        .any(|(k, v)| k == "continuation-token" && v == "next/+=%")
                );
            } else {
                assert!(parts.uri.query().is_none());
            }
        }
        let (items,token)=parse(Provider::S3,br#"<ListAllMyBucketsResult><Buckets><Bucket><Name>test</Name><BucketRegion>region-a</BucketRegion></Bucket></Buckets><ContinuationToken>abc</ContinuationToken></ListAllMyBucketsResult>"#).unwrap();
        assert_eq!(token.as_deref(), Some("abc"));
        let (tos, _) = parse(
            Provider::Tos,
            br#"{"Buckets":[{"Name":"test","Location":"region-a"}]}"#,
        )
        .unwrap();
        assert_eq!(items, tos);
        assert_eq!(items[0].region, "region-a");
        assert!(parse(Provider::Tos, b"{}").is_err());
        let (plain, _) = parse(Provider::S3,
            br#"<ListAllMyBucketsResult><Buckets><Bucket><Name>lab</Name></Bucket></Buckets></ListAllMyBucketsResult>"#
        ).unwrap();
        assert_eq!(plain[0].name, "lab");
        assert!(plain[0].region.is_empty());
    }
}
