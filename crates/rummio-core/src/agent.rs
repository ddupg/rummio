//! Local, revocable read capabilities. The launcher receives the token once.
use super::{Client, Error, Meter, Object, Properties, Source, State, check_key};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::Mutex, task, time::timeout};
use uuid::Uuid;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS grants (
    id TEXT PRIMARY KEY, digest BLOB UNIQUE NOT NULL, name TEXT NOT NULL,
    account TEXT NOT NULL REFERENCES accounts(id), revision INTEGER NOT NULL,
    bucket TEXT NOT NULL, prefix TEXT NOT NULL, day INTEGER NOT NULL DEFAULT 0,
    calls INTEGER NOT NULL DEFAULT 0, reserved INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS preview_grants(
    grant_id TEXT PRIMARY KEY REFERENCES grants(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS leases (
    id TEXT PRIMARY KEY, grant_id TEXT NOT NULL REFERENCES grants(id) ON DELETE CASCADE,
    expires INTEGER NOT NULL
);";
const READ_LIMIT: u64 = 4 * 1024 * 1024;
const DAILY_LIMIT: u64 = 256 * 1024 * 1024;
const MAX_ROWS: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Grant {
    pub id: String,
    pub name: String,
    pub account: String,
    pub bucket: String,
    pub prefix: String,
    pub active: bool,
    pub preview: bool,
}

impl Grant {
    fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            account: row.get(2)?,
            bucket: row.get(3)?,
            prefix: row.get(4)?,
            active: row.get(5)?,
            preview: row.get(8)?,
        })
    }
    fn check(&self, path: &str) -> Result<(), Error> {
        if !self.active
            || !path.starts_with(&self.prefix)
            || path.len() > 1024
            || check_key(path).is_err()
        {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}
const SELECT: &str =
    "SELECT g.id,g.name,a.name,g.bucket,g.prefix,g.revision=a.revision,g.account,g.revision,EXISTS(SELECT 1 FROM preview_grants p WHERE p.grant_id=g.id)
    FROM grants g JOIN accounts a ON a.id=g.account";
fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

impl State {
    fn issue(
        &self,
        source: Source,
        prefix: String,
        name: String,
        preview: bool,
    ) -> Result<(Grant, String), Error> {
        let (account, _) = self.resolve(&source)?;
        account.target(&source.bucket)?;
        if name.trim().is_empty()
            || name.len() > 100
            || prefix.len() > 1024
            || (!prefix.is_empty() && !prefix.ends_with('/'))
        {
            return Err(Error::Forbidden);
        }
        check_key(&prefix)?;
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let grant = Grant {
            id: Uuid::new_v4().to_string(),
            name,
            account: account.name,
            bucket: source.bucket,
            prefix,
            active: true,
            preview,
        };
        let mut db = self.db()?;
        let tx = db.transaction()?;
        tx.execute("INSERT INTO grants(id,digest,name,account,revision,bucket,prefix) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![grant.id,digest(&token),grant.name,source.account,source.revision,grant.bucket,grant.prefix])?;
        if preview {
            tx.execute(
                "INSERT INTO preview_grants(grant_id) VALUES(?1)",
                [&grant.id],
            )?;
        }
        tx.commit()?;
        Ok((grant, token))
    }
    fn grants(&self) -> Result<Vec<Grant>, Error> {
        let db = self.db()?;
        let mut stmt = db.prepare(&format!("{SELECT} ORDER BY g.rowid"))?;
        Ok(stmt.query_map([], Grant::row)?.collect::<Result<_, _>>()?)
    }
    fn authorize(&self, hash: &[u8]) -> Result<(Grant, Source), Error> {
        let (grant, account, revision) = self
            .db()?
            .query_row(
                &format!("{SELECT} WHERE g.digest=?1 AND g.revision=a.revision"),
                [hash],
                |r| Ok((Grant::row(r)?, r.get(6)?, r.get(7)?)),
            )
            .optional()?
            .ok_or(Error::Forbidden)?;
        let source = Source {
            account,
            revision,
            bucket: grant.bucket.clone(),
        };
        self.resolve(&source)?
            .0
            .target(&source.bucket)
            .map_err(|_| Error::Forbidden)?;
        Ok((grant, source))
    }
    pub(super) fn claim(&self, hash: &[u8], path: &str) -> Result<Lease, Error> {
        let (grant, source) = self.authorize(hash)?;
        grant.check(path)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM leases WHERE expires<=unixepoch()", [])?;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM leases WHERE grant_id=?1",
            [&grant.id],
            |r| r.get(0),
        )?;
        let total: i64 = tx.query_row("SELECT count(*) FROM leases", [], |r| r.get(0))?;
        if count >= 2 || total >= 8 {
            return Err(Error::Budget);
        }
        tx.execute("UPDATE grants SET day=unixepoch()/86400,calls=0,reserved=0 WHERE id=?1 AND day!=unixepoch()/86400",[&grant.id])?;
        let day=tx.query_row("UPDATE grants SET calls=calls+1,reserved=reserved+?2
            WHERE id=?1 AND reserved+?2<=?3 AND calls<1000 AND revision=(SELECT revision FROM accounts WHERE id=grants.account)
            RETURNING day",params![grant.id,READ_LIMIT as i64,DAILY_LIMIT as i64],|r|r.get(0)).optional()?.ok_or(Error::Budget)?;
        let id = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO leases VALUES(?1,?2,unixepoch()+60)",
            params![id, grant.id],
        )?;
        tx.commit()?;
        Ok(Lease {
            state: self.clone(),
            id,
            grant,
            day,
            source,
            meter: Meter::limited(READ_LIMIT),
        })
    }
}

// Reserve before dispatch. A crash leaves the reservation charged until the next UTC day.
pub(super) struct Lease {
    state: State,
    id: String,
    grant: Grant,
    day: i64,
    source: Source,
    meter: Meter,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let (state, id, grant, day) = (
            self.state.clone(),
            self.id.clone(),
            self.grant.id.clone(),
            self.day,
        );
        let unused = READ_LIMIT.saturating_sub(self.meter.usage().bytes);
        task::spawn_blocking(move || -> Result<(), Error> {
            let mut db = state.db()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute("DELETE FROM leases WHERE id=?1", [id])?;
            tx.execute(
                "UPDATE grants SET reserved=reserved-?1 WHERE id=?2 AND day=?3",
                params![unused as i64, grant, day],
            )?;
            tx.commit()?;
            Ok(())
        });
    }
}

async fn local<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    task::spawn_blocking(f).await.map_err(|_| Error::Stopped)?
}
impl Client {
    pub async fn grant(
        &self,
        source: Source,
        prefix: String,
        name: String,
    ) -> Result<(Grant, String), Error> {
        let state = self.state.clone();
        local(move || state.issue(source, prefix, name, false)).await
    }
    pub async fn grant_with_preview(
        &self,
        source: Source,
        prefix: String,
        name: String,
    ) -> Result<(Grant, String), Error> {
        let state = self.state.clone();
        local(move || state.issue(source, prefix, name, true)).await
    }
    pub async fn grants(&self) -> Result<Vec<Grant>, Error> {
        let state = self.state.clone();
        local(move || state.grants()).await
    }
    pub async fn revoke(&self, id: String) -> Result<(), Error> {
        let state = self.state.clone();
        local(move || {
            state
                .db()?
                .execute("DELETE FROM grants WHERE id=?1", [id])?;
            Ok(())
        })
        .await
    }
    pub fn agent(&self, token: &str) -> Agent {
        Agent {
            client: self.clone(),
            hash: digest(token),
            cursor: Default::default(),
        }
    }
}

struct Cursor {
    id: String,
    prefix: String,
    created: Instant,
    pages: rummio_storage::Pages,
    meter: Meter,
}
#[derive(Serialize)]
pub struct Page {
    pub objects: Vec<Object>,
    pub cursor: Option<String>,
}
#[derive(Clone)]
pub struct Agent {
    client: Client,
    hash: Vec<u8>,
    cursor: Arc<Mutex<Option<Cursor>>>,
}
impl Agent {
    pub async fn tables(&self) -> Result<Vec<crate::catalog::Table>, Error> {
        let state = self.client.state.clone();
        let hash = self.hash.clone();
        let tables = local(move || {
            let (grant, source) = state.authorize(&hash)?;
            if !grant.preview {
                return Err(Error::Forbidden);
            }
            Ok(state
                .catalog()?
                .into_iter()
                .filter_map(|e| e.table)
                .filter(|table| {
                    table.source == source
                        && table.root().is_ok_and(|root| grant.check(root).is_ok())
                        && grant.check(&table.location).is_ok()
                })
                .collect())
        })
        .await?;
        self.location().await?;
        Ok(tables)
    }
    pub async fn table(
        &self,
        namespace: &[String],
        name: &str,
    ) -> Result<crate::catalog::Table, Error> {
        self.tables()
            .await?
            .into_iter()
            .find(|t| t.namespace == namespace && t.name == name)
            .ok_or(Error::Forbidden)
    }
    #[cfg(feature = "parquet")]
    pub async fn preview_file(
        &self,
        key: String,
        request: crate::preview::Request,
    ) -> Result<crate::preview::Preview, Error> {
        if key.ends_with('/') {
            return Err(Error::Forbidden);
        }
        self.read_preview(key, request, None).await
    }
    #[cfg(feature = "parquet")]
    pub async fn sample(
        &self,
        namespace: &[String],
        name: &str,
        request: crate::preview::Request,
    ) -> Result<crate::preview::Preview, Error> {
        let table = self.table(namespace, name).await?;
        self.read_preview(table.location, request, Some((table.source, table.format)))
            .await
    }
    #[cfg(feature = "parquet")]
    async fn read_preview(
        &self,
        key: String,
        request: crate::preview::Request,
        registered: Option<(Source, crate::Format)>,
    ) -> Result<crate::preview::Preview, Error> {
        let lease = self.lease(key.clone()).await?;
        if !lease.grant.preview {
            return Err(Error::Forbidden);
        }
        let format = if let Some((source, format)) = registered {
            if source != lease.source {
                return Err(Error::Forbidden);
            }
            lease
                .grant
                .check(format.root(&key).ok_or(Error::Forbidden)?)?;
            Some(format)
        } else {
            None
        };
        let out = self
            .client
            .preview(
                lease.source.clone(),
                &key,
                format,
                request,
                lease.meter.clone(),
            )
            .await;
        self.location().await?;
        if lease.meter.usage().bytes > READ_LIMIT {
            return Err(Error::Budget);
        }
        out
    }

    pub async fn location(&self) -> Result<Grant, Error> {
        let state = self.client.state.clone();
        let hash = self.hash.clone();
        local(move || state.authorize(&hash).map(|v| v.0)).await
    }
    async fn lease(&self, path: String) -> Result<Lease, Error> {
        let state = self.client.state.clone();
        let hash = self.hash.clone();
        local(move || state.claim(&hash, &path)).await
    }
    pub async fn stat(&self, key: String) -> Result<Properties, Error> {
        let lease = self.lease(key.clone()).await?;
        let props = timeout(
            Duration::from_secs(30),
            self.client
                .stat(lease.source.clone(), &key, lease.meter.clone()),
        )
        .await
        .map_err(|_| Error::Stopped)??;
        self.location().await?;
        Ok(props)
    }
    pub async fn list(
        &self,
        prefix: String,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<Page, Error> {
        if limit == 0 || limit > MAX_ROWS {
            return Err(Error::Budget);
        }
        let mut lease = self.lease(prefix.clone()).await?;
        let mut slot = self.cursor.try_lock().map_err(|_| Error::Budget)?;
        let result = timeout(Duration::from_secs(30), async {
            let _permit = self
                .client
                .permits
                .acquire()
                .await
                .map_err(|_| Error::Stopped)?;
            let mut stream = if let Some(id) = cursor {
                if !slot.as_ref().is_some_and(|c| {
                    c.id == id
                        && c.prefix == prefix
                        && c.created.elapsed() < Duration::from_secs(60)
                }) {
                    return Err(Error::Cursor);
                }
                slot.take().ok_or(Error::Cursor)?
            } else {
                let store = self
                    .client
                    .store(lease.source.clone(), lease.meter.clone())
                    .await?;
                Cursor {
                    id: String::new(),
                    prefix: prefix.clone(),
                    created: Instant::now(),
                    pages: store.list(&prefix).await?,
                    meter: lease.meter.clone(),
                }
            };
            stream.meter.reset_page();
            lease.meter = stream.meter.clone();
            let rows = stream.pages.next(limit).await;

            for row in rows.as_ref().into_iter().flatten() {
                lease.grant.check(&format!("{prefix}{}", row.name))?;
            }
            Ok::<_, Error>((stream, rows?))
        })
        .await
        .map_err(|_| Error::Stopped)??;
        let (mut stream, objects) = result;
        self.location().await?;
        let next = if stream.pages.finished() {
            *slot = None;
            None
        } else {
            stream.id = Uuid::new_v4().to_string();
            let id = stream.id.clone();
            *slot = Some(stream);
            Some(id)
        };

        Ok(Page {
            objects,
            cursor: next,
        })
    }
}
