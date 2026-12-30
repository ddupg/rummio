//! Shared account state, credential references and read-only browsing.
mod state;
pub use rummio_storage::{Credentials, Object, Provider, https_endpoint};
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
    #[error("Could not open or update local account data.")]
    Database(#[from] rusqlite::Error),
    #[error("The account data is incomplete or invalid.")]
    InvalidAccount,
    #[error("The account changed. Reload it before continuing.")]
    Stale,
    #[error("The account is missing or disabled.")]
    Missing,
    #[error("Credentials are unavailable. Update this account in Keychain.")]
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

impl Region {
    pub fn endpoint(&self, provider: Provider) -> Result<String, Error> {
        let code = &self.code;
        let host = match (provider, self.network) {
            (Provider::Tos, Network::Public) => format!("tos-{code}.volces.com"),
            (Provider::Tos, Network::Private) => format!("tos-{code}.ivolces.com"),
            (Provider::S3, Network::Public) => format!("s3.{code}.amazonaws.com"),
            _ => self.custom_endpoint.clone(),
        };
        Ok(https_endpoint(&host)?)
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
        let mut seen = std::collections::HashSet::new();
        for r in &self.regions {
            if !seen.insert(&r.code)
                || r.code.is_empty()
                || !r
                    .code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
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

    async fn store(&self, source: Source) -> Result<Store, Error> {
        let state = self.state.clone();
        let operators = self.operators.clone();
        task::spawn_blocking(move || {
            let (account, key) = state.resolve(&source)?;
            let target = account.target(&source.bucket)?;
            let credentials = state.credentials(&key)?;
            let mut cache = operators.lock().unwrap();
            cache.retain(|s, entry| {
                entry.last_used.elapsed() < Duration::from_secs(300)
                    && (s.account != source.account || s.revision == source.revision)
            });
            if let Some(entry) = cache.get_mut(&source)
                && entry.credentials == credentials
            {
                entry.last_used = Instant::now();
                return Ok(entry.store.clone());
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
            Ok(store)
        })
        .await
        .map_err(|_| Error::Stopped)?
    }

    pub fn browse(&self, source: Source, prefix: String) -> Listing {
        let (sender, receiver) = mpsc::channel(2);
        let client = self.clone();
        let worker = tokio::spawn(async move {
            let run = async {
                let _permit = client.permits.acquire().await.map_err(|_| Error::Stopped)?;
                let store = client.store(source).await?;
                let mut pages = store.list(&prefix).await?;
                let mut limit = 40;
                while !pages.finished() {
                    let page = timeout(Duration::from_secs(30), pages.next(limit))
                        .await
                        .map_err(|_| rummio_storage::Error::Timeout)??;
                    if !page.is_empty() {
                        sender.send(Ok(page)).await.map_err(|_| Error::Stopped)?;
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
