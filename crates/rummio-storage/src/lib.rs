//! Read-only object storage. Credentials are always supplied by the caller.
use futures_util::TryStreamExt;
use opendal::{ErrorKind, Lister, Operator, services};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use zeroize::ZeroizeOnDrop;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
    Tos,
    S3,
}

impl Provider {
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Tos => "tos://",
            Self::S3 => "s3://",
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, ZeroizeOnDrop)]
pub struct Credentials {
    access_key: String,
    secret_key: String,
    token: String,
}

impl Credentials {
    pub fn new(access_key: String, secret_key: String, token: String) -> Result<Self, Error> {
        let value = Self {
            access_key,
            secret_key,
            token,
        };
        value.validate()?;
        Ok(value)
    }
    fn validate(&self) -> Result<(), Error> {
        if self.access_key.trim().is_empty()
            || self.secret_key.trim().is_empty()
            || [&self.access_key, &self.secret_key, &self.token]
                .iter()
                .any(|v| v.chars().any(char::is_control))
        {
            return Err(Error::Credentials);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Target {
    pub provider: Provider,
    pub region: String,
    pub endpoint: String,
    pub bucket: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("Access key and secret access key are required.")]
    Credentials,
    #[error("Use an HTTPS endpoint without a path, query or credentials.")]
    Endpoint,
    #[error("Invalid bucket name or region.")]
    Target,
    #[error("This path cannot be addressed without changing the original key.")]
    LossyKey,
    #[error("The storage service returned an unexpected path.")]
    UnexpectedPath,
    #[error("Access denied. Check the credentials and permissions for this location.")]
    Denied,
    #[error("The requested bucket or object was not found.")]
    NotFound,
    #[error("Storage request failed. Check the endpoint and network.")]
    Transport,
    #[error("The storage request timed out.")]
    Timeout,
}

impl From<opendal::Error> for Error {
    fn from(err: opendal::Error) -> Self {
        match err.kind() {
            ErrorKind::PermissionDenied => Self::Denied,
            ErrorKind::NotFound => Self::NotFound,
            _ => Self::Transport,
        }
    }
}

pub fn https_endpoint(value: &str) -> Result<String, Error> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().any(char::is_whitespace)
        || value.contains(['@', '?', '#', '\\'])
    {
        return Err(Error::Endpoint);
    }
    let host = value.strip_prefix("https://").unwrap_or(value);
    let host = host.strip_suffix('/').unwrap_or(host);
    if host.is_empty() || host.contains('/') || host.ends_with(':') {
        return Err(Error::Endpoint);
    }
    let url = url::Url::parse(&format!("https://{host}")).map_err(|_| Error::Endpoint)?;
    if url.host().is_none() || url.path() != "/" {
        return Err(Error::Endpoint);
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

pub fn check_key(key: &str) -> Result<(), Error> {
    if key.starts_with('/')
        || key.contains("//")
        || key.split('/').any(|part| matches!(part, "." | ".."))
    {
        return Err(Error::LossyKey);
    }
    Ok(())
}

#[derive(Clone)]
pub struct Store(Operator);

impl Store {
    pub fn open(target: &Target, credentials: &Credentials) -> Result<Self, Error> {
        credentials.validate()?;
        let endpoint = https_endpoint(&target.endpoint)?;
        let safe = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                && !s.contains("..")
        };
        if !safe(&target.region) || !safe(&target.bucket) {
            return Err(Error::Target);
        }
        let operator = match target.provider {
            Provider::Tos => {
                let mut builder = services::Tos::default()
                    .bucket(&target.bucket)
                    .endpoint(&endpoint)
                    .region(&target.region)
                    .disable_config_load()
                    .access_key_id(&credentials.access_key)
                    .secret_access_key(&credentials.secret_key);
                if !credentials.token.is_empty() {
                    builder = builder.security_token(&credentials.token);
                }
                Operator::new(builder)?
            }
            Provider::S3 => {
                let mut builder = services::S3::default()
                    .bucket(&target.bucket)
                    .endpoint(&endpoint)
                    .region(&target.region)
                    .disable_config_load()
                    .disable_ec2_metadata()
                    .access_key_id(&credentials.access_key)
                    .secret_access_key(&credentials.secret_key);
                if !credentials.token.is_empty() {
                    builder = builder.session_token(&credentials.token);
                }
                Operator::new(builder)?
            }
        };
        Ok(Self(operator))
    }

    pub async fn list(&self, prefix: &str) -> Result<Pages, Error> {
        check_key(prefix)?;
        if !prefix.is_empty() && !prefix.ends_with('/') {
            return Err(Error::LossyKey);
        }
        let lister = self
            .0
            .lister_with(prefix)
            .recursive(false)
            .limit(256)
            .await?;
        Ok(Pages {
            prefix: prefix.to_owned(),
            lister,
            finished: false,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub name: String,
    pub size: Option<u64>,
    pub modified: Option<String>,
    pub etag: Option<String>,
}

pub struct Pages {
    prefix: String,
    lister: Lister,
    finished: bool,
}

impl Pages {
    pub async fn next(&mut self, limit: usize) -> Result<Vec<Object>, Error> {
        let limit = limit.clamp(1, 1024);
        let mut rows = Vec::with_capacity(limit);
        while !self.finished && rows.len() < limit {
            let Some(entry) = self.lister.try_next().await? else {
                self.finished = true;
                break;
            };
            let path = entry.path();
            if path == self.prefix || path == "/" && self.prefix.is_empty() {
                continue;
            }
            let name = path
                .strip_prefix(&self.prefix)
                .ok_or(Error::UnexpectedPath)?;
            let meta = entry.metadata();
            if name.is_empty()
                || name.trim_end_matches('/').contains('/')
                || meta.is_dir() != name.ends_with('/')
            {
                return Err(Error::UnexpectedPath);
            }
            rows.push(Object {
                name: name.to_owned(),
                size: meta.is_file().then(|| meta.content_length()),
                modified: meta.last_modified().map(|v| v.to_string()),
                etag: meta.etag().map(str::to_owned),
            });
        }
        Ok(rows)
    }
    pub fn finished(&self) -> bool {
        self.finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_pass_ambiguous_addresses_to_the_sdk() {
        for bad in [
            "http://host",
            "https://user@example.com",
            "host/path",
            "host//",
            "https://",
            "host:",
            "host?q=x",
            "host#fragment",
            "",
        ] {
            assert_eq!(https_endpoint(bad), Err(Error::Endpoint));
        }
        assert_eq!(
            https_endpoint("example.com:8443").unwrap(),
            "https://example.com:8443"
        );
        for key in ["/a", "a//b", "a/../b", "./b"] {
            assert_eq!(check_key(key), Err(Error::LossyKey));
        }
        for key in ["", " abc ", "a/目录/", "a#?%2F"] {
            check_key(key).unwrap();
        }
    }

    #[tokio::test]
    async fn pages_are_shallow_bounded_and_preserve_names() {
        let op = Operator::new(services::Memory::default()).unwrap();
        for key in ["data/a", "data/b", "data/子目录/x", "other/ignored"] {
            op.write(key, "example").await.unwrap();
        }
        let mut pages = Store(op).list("data/").await.unwrap();
        let mut names = Vec::new();
        while !pages.finished() {
            let page = pages.next(2).await.unwrap();
            assert!(page.len() <= 2);
            names.extend(page.into_iter().map(|v| v.name));
        }
        names.sort();
        assert_eq!(names, ["a", "b", "子目录/"]);
    }
}

#[cfg(test)]
mod providers {
    use super::*;
    use http::{Request, Response};
    use opendal::{Buffer, HttpBody, HttpTransport, HttpTransporter, OperationContext};
    use std::sync::{Arc, Mutex};

    struct Fixture {
        requests: Arc<Mutex<Vec<String>>>,
        pages: Mutex<std::collections::VecDeque<(u16, &'static str)>>,
    }
    impl HttpTransport for Fixture {
        async fn fetch(&self, request: Request<Buffer>) -> opendal::Result<Response<HttpBody>> {
            assert_eq!(request.method(), http::Method::GET);
            assert!(request.headers().contains_key("authorization"));
            self.requests
                .lock()
                .unwrap()
                .push(request.uri().query().unwrap_or_default().to_string());
            let (code, body) = self
                .pages
                .lock()
                .unwrap()
                .pop_front()
                .expect("extra HTTP request");
            Ok(Response::builder()
                .status(code)
                .body(HttpBody::new(
                    futures_util::stream::iter([Ok(Buffer::from(body.as_bytes()))]),
                    Some(body.len() as u64),
                ))
                .unwrap())
        }
    }

    const TOS_ONE: &str = r#"{"Name":"test-bucket","Prefix":"data/","KeyCount":1,"MaxKeys":256,"IsTruncated":true,"Delimiter":"/","NextContinuationToken":"second","CommonPrefixes":[{"Prefix":"data/dir/"}],"Contents":[]}"#;
    const TOS_TWO: &str = r#"{"Name":"test-bucket","Prefix":"data/","KeyCount":1,"MaxKeys":256,"IsTruncated":false,"Delimiter":"/","Contents":[{"Key":"data/子 #+.txt","Size":17,"LastModified":"2026-12-01T12:30:00.000Z"}],"CommonPrefixes":[]}"#;
    const S3_ONE: &str = r#"<ListBucketResult><Name>test-bucket</Name><Prefix>data/</Prefix><IsTruncated>true</IsTruncated><NextContinuationToken>second</NextContinuationToken><CommonPrefixes><Prefix>data/dir/</Prefix></CommonPrefixes></ListBucketResult>"#;
    const S3_TWO: &str = r#"<ListBucketResult><Name>test-bucket</Name><Prefix>data/</Prefix><IsTruncated>false</IsTruncated><Contents><Key>data/子 #+.txt</Key><Size>17</Size><LastModified>2026-12-01T12:30:00.000Z</LastModified></Contents></ListBucketResult>"#;

    fn scripted(
        provider: Provider,
        pages: Vec<(u16, &'static str)>,
    ) -> (Store, Arc<Mutex<Vec<String>>>) {
        let target = Target {
            provider,
            bucket: "test-bucket".into(),
            endpoint: "example.invalid".into(),
            region: "test-1".into(),
        };
        let credentials = Credentials::new(
            "example".into(),
            "offline-fixture".into(),
            "temporary".into(),
        )
        .unwrap();
        let op = Store::open(&target, &credentials).unwrap().0;
        let requests = Arc::new(Mutex::new(vec![]));
        let transport = Fixture {
            requests: requests.clone(),
            pages: Mutex::new(pages.into()),
        };
        let ctx = OperationContext::new().with_http_transport(HttpTransporter::new(transport));
        (Store(op.with_context(ctx)), requests)
    }

    #[tokio::test]
    async fn both_providers_stream_the_first_entry_before_requesting_the_next_page() {
        for (provider, first, second) in [
            (Provider::Tos, TOS_ONE, TOS_TWO),
            (Provider::S3, S3_ONE, S3_TWO),
        ] {
            let (store, requests) = scripted(provider, vec![(200, first), (200, second)]);
            let mut pages = store.list("data/").await.unwrap();
            let dirs = pages.next(1).await.unwrap();
            assert_eq!(dirs[0].name, "dir/");
            assert_eq!(requests.lock().unwrap().len(), 1);
            let files = pages.next(128).await.unwrap();
            assert!(pages.finished());
            assert_eq!(files[0].size, Some(17));
            assert_eq!(files[0].name, "子 #+.txt");
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 2);
            assert!(requests[1].contains("continuation-token=second"));
        }
    }

    #[tokio::test]
    async fn both_providers_report_denial_and_do_not_retry_other_accounts() {
        for (provider, body) in [
            (
                Provider::Tos,
                r#"{"Code":"AccessDenied","Message":"Denied"}"#,
            ),
            (
                Provider::S3,
                "<Error><Code>AccessDenied</Code><Message>Denied</Message></Error>",
            ),
        ] {
            let (store, requests) = scripted(provider, vec![(403, body)]);
            let mut pages = store.list("data/").await.unwrap();
            assert_eq!(pages.next(10).await, Err(Error::Denied));
            assert_eq!(requests.lock().unwrap().len(), 1);
        }
    }
}
