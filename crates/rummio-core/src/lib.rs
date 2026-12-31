//! Shared account state, credential references and read-only browsing.
pub mod agent;
pub mod catalog;
mod format;
mod state;
pub use format::{Detection, Format};
#[cfg(feature = "parquet")]
mod probe;

pub use rummio_storage::{
    Credentials, Meter, Object, Properties, Provider, Usage, check_key, https_endpoint,
};
use rummio_storage::{Store, Target};
use serde::{Deserialize, Serialize};
pub use state::State;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use thiserror::Error;
use tokio::{
    sync::{Semaphore, mpsc},
    task,
    time::timeout,
};

#[derive(Debug, Error)]
pub enum Error {
    #[error("Enter a valid group or table name.")]
    CatalogName,
    #[error("Create the parent group first.")]
    CatalogParent,
    #[error("A group or table already has that name.")]
    CatalogConflict,
    #[error("A group cannot be moved into itself or a descendant.")]
    CatalogCycle,
    #[error("The entry is missing or the group is not empty.")]
    CatalogOccupied,
    #[cfg(feature = "parquet")]
    #[error(transparent)]
    Preview(#[from] rummio_preview::Error),
    #[error("Access denied. Check the grant in Rummio.")]
    Forbidden,
    #[error("The request exceeds the current access budget.")]
    Budget,
    #[error("The cursor expired. Start a new listing.")]
    Cursor,
    #[error("Could not open or update local account data.")]
    Database(#[from] rusqlite::Error),
    #[error("The account data is incomplete or invalid.")]
    InvalidAccount,
    #[error("The account changed. Reload it before continuing.")]
    Stale,
    #[error("Account, region or bucket unavailable. Re-enable it or add the bucket again.")]
    Missing,
    #[error("Could not unlock the local vault. Check Keychain access and retry.")]
    Unlock,
    #[error("Credentials unavailable. Update the keys in account settings.")]
    Credentials,
    #[error("The background operation stopped.")]
    Stopped,
    #[error(transparent)]
    Storage(#[from] rummio_storage::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Network {
    Public,
    Private,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub code: String,
    pub enabled: bool,
    pub network: Network,
    pub custom_endpoint: String,
    pub discover: bool,
}

impl Network {
    pub fn default_host(self, provider: Provider, code: &str) -> Option<String> {
        match (provider, self) {
            (Provider::Tos, Self::Public) => Some(format!("tos-{code}.volces.com")),
            (Provider::Tos, Self::Private) => Some(format!("tos-{code}.ivolces.com")),
            (Provider::S3, Self::Public) => Some(format!("s3.{code}.amazonaws.com")),
            _ => None,
        }
    }
}

pub fn valid_region_code(code: &str, s3_compatible: bool) -> bool {
    !code.is_empty()
        && !code.contains("..")
        && code.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b == b'-' || (s3_compatible && matches!(b, b'_' | b'.'))
        })
}

impl Region {
    pub fn endpoint(&self, provider: Provider) -> Result<String, Error> {
        Ok(https_endpoint(
            &self
                .network
                .default_host(provider, &self.code)
                .unwrap_or_else(|| self.custom_endpoint.clone()),
        )?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bucket {
    pub name: String,
    pub region: String,
    pub manual: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub revision: i64,
    pub name: String,
    pub provider: Provider,
    /// A single S3 endpoint whose signing region need not be an AWS region.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub s3_compatible: bool,
    pub regions: Vec<Region>,
    pub buckets: Vec<Bucket>,
}

impl Account {
    pub fn new(name: String, provider: Provider) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            revision: 0,
            name,
            provider,
            s3_compatible: false,
            regions: vec![],
            buckets: vec![],
        }
    }

    fn validate(&self) -> Result<(), Error> {
        if uuid::Uuid::parse_str(&self.id).is_err()
            || self.name.trim().is_empty()
            || !self.regions.iter().any(|r| r.enabled)
        {
            return Err(Error::InvalidAccount);
        }
        if self.s3_compatible
            && (self.provider != Provider::S3
                || self.regions.len() != 1
                || self.regions[0].network != Network::Custom)
        {
            return Err(Error::InvalidAccount);
        }
        let mut seen = std::collections::HashSet::new();
        for r in &self.regions {
            if !seen.insert(&r.code) || !valid_region_code(&r.code, self.s3_compatible) {
                return Err(Error::InvalidAccount);
            }
            r.endpoint(self.provider)?;
            if !r.custom_endpoint.is_empty() {
                https_endpoint(&r.custom_endpoint)?;
            }
        }
        let mut names = std::collections::HashSet::new();
        if self
            .buckets
            .iter()
            .any(|b| !names.insert(&b.name) || b.name.is_empty() || !seen.contains(&b.region))
        {
            return Err(Error::InvalidAccount);
        }
        Ok(())
    }

    pub fn target(&self, bucket: &str) -> Result<Target, Error> {
        let b = self
            .buckets
            .iter()
            .find(|b| b.name == bucket)
            .ok_or(Error::Missing)?;
        let region = self
            .regions
            .iter()
            .find(|r| r.enabled && r.code == b.region && (r.discover || b.manual))
            .ok_or(Error::Missing)?;
        Ok(Target {
            provider: self.provider,
            region: b.region.clone(),
            bucket: b.name.clone(),
            endpoint: region.endpoint(self.provider)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    pub account: String,
    pub revision: i64,
    pub bucket: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Favorite {
    pub account: String,
    pub bucket: String,
    pub prefix: String,
}

struct CachedStore {
    last_used: Instant,
    credentials: Credentials,
    store: Store,
}

#[derive(Clone)]
pub struct Client {
    state: State,
    operators: Arc<Mutex<HashMap<Source, CachedStore>>>,
    permits: Arc<Semaphore>,
}

impl Client {
    pub fn new(state: State) -> Self {
        Self {
            state,
            operators: Default::default(),
            permits: Arc::new(Semaphore::new(8)),
        }
    }

    pub async fn accounts(&self) -> Result<Vec<Account>, Error> {
        let state = self.state.clone();
        task::spawn_blocking(move || state.accounts())
            .await
            .map_err(|_| Error::Stopped)?
    }

    pub async fn access_key_id(&self, account: String, revision: i64) -> Result<String, Error> {
        let state = self.state.clone();
        task::spawn_blocking(move || state.access_key_id(account, revision))
            .await
            .map_err(|_| Error::Stopped)?
    }

    pub async fn favorites(&self) -> Result<Vec<Favorite>, Error> {
        let state = self.state.clone();
        task::spawn_blocking(move || state.favorites())
            .await
            .map_err(|_| Error::Stopped)?
    }

    pub async fn set_favorite(&self, fav: Favorite, add: bool) -> Result<(), Error> {
        let state = self.state.clone();
        task::spawn_blocking(move || state.set_favorite(fav, add))
            .await
            .map_err(|_| Error::Stopped)?
    }

    pub async fn discover(&self, account: String, revision: i64) -> Result<Account, Error> {
        let _permit = self.permits.acquire().await.map_err(|_| Error::Stopped)?;
        let state = self.state.clone();
        let (account, creds) = task::spawn_blocking(move || {
            let (a, key) = state.resolve_account(&account, revision)?;
            let credentials = state.credentials_for(&a, &key)?;
            Ok::<_, Error>((a, credentials))
        })
        .await
        .map_err(|_| Error::Stopped)??;
        let r = account
            .regions
            .iter()
            .find(|r| r.enabled && r.discover)
            .ok_or(Error::Missing)?;
        let listed = timeout(
            Duration::from_secs(45),
            rummio_storage::discover(
                account.provider,
                &r.code,
                &r.endpoint(account.provider)?,
                &creds,
            ),
        )
        .await
        .map_err(|_| rummio_storage::Error::Timeout)??;
        let state = self.state.clone();
        task::spawn_blocking(move || state.discovered(account, listed))
            .await
            .map_err(|_| Error::Stopped)?
    }

    pub async fn stat(&self, source: Source, key: &str, meter: Meter) -> Result<Properties, Error> {
        let _permit = self.permits.acquire().await.map_err(|_| Error::Stopped)?;
        let store = self.store(source, meter.clone()).await?;
        let result = store.stat(key).await;
        meter.first_batch();
        Ok(result?)
    }

    pub async fn save(
        &self,
        account: Account,
        credentials: Option<Credentials>,
    ) -> Result<Account, Error> {
        let state = self.state.clone();
        let updated = task::spawn_blocking(move || state.save(account, credentials))
            .await
            .map_err(|_| Error::Stopped)??;
        self.operators
            .lock()
            .unwrap()
            .retain(|s, _| s.account != updated.id);
        Ok(updated)
    }

    async fn store(&self, source: Source, meter: Meter) -> Result<Store, Error> {
        let state = self.state.clone();
        let operators = self.operators.clone();
        task::spawn_blocking(move || {
            let (account, key) = state.resolve(&source)?;
            let target = account.target(&source.bucket)?;
            let credentials = state.credentials_for(&account, &key)?;
            let mut cache = operators.lock().unwrap();
            cache.retain(|s, entry| {
                entry.last_used.elapsed() < Duration::from_secs(300)
                    && (s.account != source.account || s.revision == source.revision)
            });
            if let Some(entry) = cache.get_mut(&source)
                && entry.credentials == credentials
            {
                entry.last_used = Instant::now();
                meter.operator_hit();
                return Ok(entry.store.measured(meter));
            }
            if cache.len() >= 16
                && let Some(oldest) = cache
                    .iter()
                    .min_by_key(|(_, v)| v.last_used)
                    .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest);
            }
            let store = Store::open(&target, &credentials)?;
            cache.insert(
                source,
                CachedStore {
                    last_used: Instant::now(),
                    credentials,
                    store: store.clone(),
                },
            );
            Ok(store.measured(meter))
        })
        .await
        .map_err(|_| Error::Stopped)?
    }

    pub fn browse(&self, source: Source, prefix: String, meter: Meter) -> Listing {
        let (sender, receiver) = mpsc::channel(2);
        let client = self.clone();
        let worker = tokio::spawn(async move {
            let run = async {
                let store = {
                    let _permit = client.permits.acquire().await.map_err(|_| Error::Stopped)?;
                    client.store(source, meter.clone()).await?
                };
                let mut pages = store.list(&prefix).await?;
                let mut limit = 40;
                while !pages.finished() {
                    let slot = sender.reserve().await.map_err(|_| Error::Stopped)?;
                    let _permit = client.permits.acquire().await.map_err(|_| Error::Stopped)?;
                    let page = timeout(Duration::from_secs(30), pages.next(limit))
                        .await
                        .map_err(|_| rummio_storage::Error::Timeout)??;
                    meter.first_batch();
                    if !page.is_empty() {
                        slot.send(Ok(page));
                    }
                    limit = 256;
                }
                Ok::<_, Error>(())
            };
            if let Err(error) = run.await {
                let _ = sender.send(Err(error)).await;
            }
        });
        Listing { receiver, worker }
    }
}

pub struct Listing {
    receiver: mpsc::Receiver<Result<Vec<Object>, Error>>,
    worker: task::JoinHandle<()>,
}

impl Listing {
    pub async fn next(&mut self) -> Option<Result<Vec<Object>, Error>> {
        self.receiver.recv().await
    }
}
impl Drop for Listing {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

#[cfg(feature = "parquet")]
pub use rummio_preview as preview;

#[cfg(feature = "parquet")]
impl Client {
    pub async fn preview(
        &self,
        source: Source,
        key: &str,
        format: Option<Format>,
        request: preview::Request,
        meter: Meter,
    ) -> Result<preview::Preview, Error> {
        if let Some(format) = format {
            format.root(key).ok_or(preview::Error::Format)?;
        }
        let _permit = self.permits.acquire().await.map_err(|_| Error::Stopped)?;
        #[cfg(feature = "iceberg")]
        let bucket = source.bucket.clone();
        let store = self
            .store(source, meter.clone().capped(preview::MAX_BYTES))
            .await?;
        let result = timeout(Duration::from_secs(45), async {
            let format = match format {
                Some(format) => format,
                None => probe::binary_format(&store, key)
                    .await?
                    .ok_or(preview::Error::Format)?,
            };
            let page = match format {
                #[cfg(feature = "lance")]
                Format::Lance => preview::dataset(&store, key, request).await,
                #[cfg(feature = "lance")]
                Format::LanceFile => preview::physical(&store, key, request).await,
                #[cfg(feature = "iceberg")]
                Format::Iceberg => preview::iceberg_file(&store, &bucket, key, request).await,
                Format::Parquet => preview::parquet(&store, key, request).await,
                #[cfg(not(all(feature = "iceberg", feature = "lance")))]
                _ => Err(preview::Error::Format),
            };
            page.map_err(Error::from)
        })
        .await
        .map_err(|_| rummio_storage::Error::Timeout)?;
        meter.first_batch();
        if meter.usage().bytes > preview::MAX_BYTES {
            return Err(Error::Budget);
        }
        result
    }
}
