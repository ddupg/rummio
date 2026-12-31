use super::{Account, Credentials, Error, Source};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{path::PathBuf, sync::Arc};
use zeroize::Zeroizing;

mod secrets;

trait Vault: Send + Sync {
    fn read(&self, key: &str) -> Result<Zeroizing<Vec<u8>>, Error>;
    fn write(&self, key: &str, value: &[u8]) -> Result<(), Error>;
    fn delete(&self, key: &str) -> Result<(), Error>;
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use security_framework::passwords::{delete_generic_password, get_generic_password};
    const SERVICE: &str = "io.github.ddupg.rummio.cloud-accounts";
    pub(super) struct Keychain;
    impl Vault for Keychain {
        fn read(&self, key: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
            get_generic_password(SERVICE, key)
                .map(Zeroizing::new)
                .map_err(|_| Error::Credentials)
        }
        fn write(&self, key: &str, value: &[u8]) -> Result<(), Error> {
            security_framework::os::macos::keychain::SecKeychain::default()
                .and_then(|kc| kc.add_generic_password(SERVICE, key, value))
                .map_err(|_| Error::Credentials)
        }
        fn delete(&self, key: &str) -> Result<(), Error> {
            delete_generic_password(SERVICE, key).map_err(|_| Error::Credentials)
        }
    }
}

#[derive(Clone)]
pub struct State {
    path: PathBuf,
    vault: Arc<dyn Vault>,
    session: Arc<secrets::Session>,
}

impl State {
    #[cfg(target_os = "macos")]
    pub fn local() -> Result<Self, Error> {
        let home = std::env::home_dir().ok_or(Error::Missing)?;
        let dir = home.join("Library/Application Support/Rummio");
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|_| Error::Missing)?;
        Self::open(dir.join("rummio.sqlite3"), Arc::new(macos::Keychain))
    }

    fn open(path: PathBuf, vault: Arc<dyn Vault>) -> Result<Self, Error> {
        let state = Self {
            path,
            vault,
            session: Arc::default(),
        };
        state.db()?.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS accounts(
                id TEXT PRIMARY KEY, name TEXT UNIQUE NOT NULL, revision INTEGER NOT NULL,
                config TEXT NOT NULL, credential_ref TEXT UNIQUE NOT NULL
             );
             CREATE TABLE IF NOT EXISTS vault_key(
                singleton INTEGER NOT NULL UNIQUE DEFAULT 1 CHECK(singleton=1), id TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS account_secrets(
                account TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, sealed BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS account_key_ids(
                account TEXT PRIMARY KEY REFERENCES account_secrets(account) ON DELETE CASCADE,
                credential_ref TEXT NOT NULL, access_key_id TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS favorites(
                account TEXT NOT NULL, bucket TEXT NOT NULL, prefix TEXT NOT NULL,
                PRIMARY KEY(account,bucket,prefix)
             );",
        )?;
        state.db()?.execute_batch(super::agent::SCHEMA)?;
        super::catalog::initialize(&mut state.db()?)?;
        Ok(state)
    }

    pub(super) fn db(&self) -> Result<Connection, Error> {
        let conn = Connection::open(&self.path)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(conn)
    }

    pub(super) fn accounts(&self) -> Result<Vec<Account>, Error> {
        let db = self.db()?;
        let mut query = db.prepare("SELECT config FROM accounts ORDER BY rowid")?;
        query
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|json| {
                let a: Account = serde_json::from_str(&json?).map_err(|_| Error::InvalidAccount)?;
                a.validate()?;
                Ok(a)
            })
            .collect()
    }

    pub(super) fn resolve(&self, source: &Source) -> Result<(Account, String), Error> {
        self.resolve_account(&source.account, source.revision)
    }

    pub(super) fn resolve_account(
        &self,
        id: &str,
        revision: i64,
    ) -> Result<(Account, String), Error> {
        let (config, key): (String, String) = self
            .db()?
            .query_row(
                "SELECT config,credential_ref FROM accounts WHERE id=?1 AND revision=?2",
                params![id, revision],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Error::Stale)?;
        let account: Account = serde_json::from_str(&config).map_err(|_| Error::InvalidAccount)?;
        if account.id != id || account.revision != revision || !key.starts_with(&format!("{id}/")) {
            return Err(Error::Stale);
        }
        account.validate()?;
        Ok((account, key))
    }

    pub(super) fn favorites(&self) -> Result<Vec<super::Favorite>, Error> {
        let db = self.db()?;
        let mut query = db.prepare("SELECT account,bucket,prefix FROM favorites ORDER BY rowid")?;
        Ok(query
            .query_map([], |r| {
                Ok(super::Favorite {
                    account: r.get(0)?,
                    bucket: r.get(1)?,
                    prefix: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    pub(super) fn set_favorite(&self, location: super::Favorite, add: bool) -> Result<(), Error> {
        let sql = if add {
            "INSERT OR IGNORE INTO favorites(account,bucket,prefix) VALUES (?1,?2,?3)"
        } else {
            "DELETE FROM favorites WHERE account=?1 AND bucket=?2 AND prefix=?3"
        };
        self.db()?.execute(
            sql,
            params![location.account, location.bucket, location.prefix],
        )?;
        Ok(())
    }

    pub(super) fn discovered(
        &self,
        mut account: Account,
        listed: Vec<rummio_storage::RemoteBucket>,
    ) -> Result<Account, Error> {
        let enabled = account
            .regions
            .iter()
            .filter(|r| r.enabled && r.discover)
            .map(|r| r.code.as_str())
            .collect::<std::collections::HashSet<_>>();
        account
            .buckets
            .retain(|b| b.manual || !enabled.contains(b.region.as_str()));
        let mut known = account
            .buckets
            .iter()
            .map(|b| b.name.clone())
            .collect::<std::collections::HashSet<_>>();
        // Discovery can suggest regions, but only the user can enable a connection.
        const MAX_REGION_SUGGESTIONS: usize = 128;
        let mut configured = account
            .regions
            .iter()
            .map(|r| r.code.as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut suggestions = Vec::new();
        for b in &listed {
            if !account.s3_compatible
                && configured.len() < MAX_REGION_SUGGESTIONS
                && super::valid_region_code(&b.region, false)
                && configured.insert(&b.region)
            {
                suggestions.push(super::Region {
                    code: b.region.clone(),
                    enabled: false,
                    endpoint: super::default_endpoint(account.provider, &b.region),
                    discover: true,
                });
            }
        }
        for mut b in listed {
            if account.s3_compatible {
                // The configured endpoint and signing scope apply to every bucket it lists.
                b.region.clone_from(&account.regions[0].code);
            } else if b.region.is_empty() {
                return Err(rummio_storage::Error::Discovery.into());
            }
            if enabled.contains(b.region.as_str()) && known.insert(b.name.clone()) {
                account.buckets.push(super::Bucket {
                    name: b.name,
                    region: b.region,
                    manual: false,
                });
            }
        }
        account.regions.extend(suggestions);
        account.validate()?;
        let json = serde_json::to_string(&account).map_err(|_| Error::InvalidAccount)?;
        // Discovery only updates the cache for the account revision that started the request.
        if self.db()?.execute(
            "UPDATE accounts SET config=?3 WHERE id=?1 AND revision=?2",
            params![account.id, account.revision, json],
        )? != 1
        {
            return Err(Error::Stale);
        }
        Ok(account)
    }

    // This display copy is never used for authentication. Match the credential
    // reference as well as the account in case an older build rotated the keys.
    fn cache_key_id(db: &Connection, key: &str, access_key_id: &str) -> Result<(), Error> {
        if db.execute(
            "INSERT INTO account_key_ids(account,credential_ref,access_key_id)
             SELECT id,credential_ref,?2 FROM accounts WHERE credential_ref=?1
             ON CONFLICT(account) DO UPDATE SET credential_ref=excluded.credential_ref,
                                                access_key_id=excluded.access_key_id",
            params![key, access_key_id],
        )? != 1
        {
            return Err(Error::Stale);
        }
        Ok(())
    }

    pub(super) fn access_key_id(&self, id: String, revision: i64) -> Result<String, Error> {
        let (account, key) = self.resolve_account(&id, revision)?;
        let db = self.db()?;
        if let Some(value) = db
            .query_row(
                "SELECT access_key_id FROM account_key_ids WHERE account=?1 AND credential_ref=?2",
                params![account.id, key],
                |row| row.get(0),
            )
            .optional()?
        {
            return Ok(value);
        }
        // Only opening settings for a legacy account requires an unlock.
        let credentials = self.credentials_for(&account, &key)?;
        Self::cache_key_id(&db, &key, credentials.access_key_id())?;
        Ok(credentials.access_key_id().to_owned())
    }

    pub(super) fn credentials_for(
        &self,
        account: &Account,
        key: &str,
    ) -> Result<Credentials, Error> {
        let may_prompt = !self.unlocked();
        let credentials = self.credentials(key)?;
        // Another process can edit the account while Keychain waits for the user.
        if may_prompt
            && !self
                .db()?
                .prepare(
                    "SELECT 1 FROM accounts WHERE id=?1 AND revision=?2 AND credential_ref=?3",
                )?
                .exists(params![account.id, account.revision, key])?
        {
            return Err(Error::Stale);
        }
        Ok(credentials)
    }

    fn credentials(&self, key: &str) -> Result<Credentials, Error> {
        let sealed: Vec<u8> = self.db()?
            .query_row(
                "SELECT sealed FROM account_secrets JOIN accounts ON accounts.id=account_secrets.account
                 WHERE credential_ref=?1",
                [key],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::Credentials)?;
        let data = self.unseal(key, &sealed)?;
        serde_json::from_slice(&data).map_err(|_| Error::Credentials)
    }

    pub(super) fn save(
        &self,
        mut account: Account,
        credentials: Option<Credentials>,
    ) -> Result<Account, Error> {
        account.validate()?;
        let mut db = self.db()?;
        let old = db
            .query_row(
                "SELECT revision,credential_ref FROM accounts WHERE id=?1",
                [&account.id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        if old.as_ref().map_or(0, |r| r.0) != account.revision {
            return Err(Error::Stale);
        }
        let previous = old.map(|r| r.1);
        if previous
            .as_ref()
            .is_some_and(|key| !key.starts_with(&format!("{}/", account.id)))
        {
            return Err(Error::Stale);
        }
        if credentials.is_some() {
            account.buckets.retain(|b| b.manual);
        }
        account.revision += 1;
        let config = serde_json::to_string(&account).map_err(|_| Error::InvalidAccount)?;
        let (key, replacement) = if let Some(secret) = credentials {
            let key = format!("{}/{}", account.id, uuid::Uuid::new_v4());
            let data = Zeroizing::new(serde_json::to_vec(&secret).map_err(|_| Error::Credentials)?);
            let sealed = self.seal(&key, &data)?;
            (key, Some((sealed, secret.access_key_id().to_owned())))
        } else {
            (previous.clone().ok_or(Error::Credentials)?, None)
        };
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = if previous.is_some() {
            tx.execute("UPDATE accounts SET name=?2,revision=?3,config=?4,credential_ref=?5 WHERE id=?1 AND revision=?3-1",params![account.id,account.name,account.revision,config,key])?
        } else {
            tx.execute("INSERT INTO accounts(id,name,revision,config,credential_ref) VALUES (?1,?2,?3,?4,?5)",params![account.id,account.name,account.revision,config,key])?
        };
        if changed != 1 {
            return Err(Error::Stale);
        }
        if let Some((sealed, access_key_id)) = replacement {
            tx.execute(
                "INSERT INTO account_secrets(account,sealed) VALUES(?1,?2)
                 ON CONFLICT(account) DO UPDATE SET sealed=excluded.sealed",
                params![account.id, sealed],
            )?;
            Self::cache_key_id(&tx, &key, &access_key_id)?;
        }
        tx.commit()?;
        Ok(account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bucket, Provider, Region};
    use std::{
        collections::HashMap,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    #[derive(Default)]
    struct FakeVault {
        items: Mutex<HashMap<String, Vec<u8>>>,
        reads: AtomicUsize,
        on_read: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }
    impl Vault for FakeVault {
        fn read(&self, key: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            let callback = self.on_read.lock().unwrap().take();
            if let Some(callback) = callback {
                callback();
            }
            self.items
                .lock()
                .unwrap()
                .get(key)
                .cloned()
                .map(Zeroizing::new)
                .ok_or(Error::Credentials)
        }
        fn write(&self, key: &str, value: &[u8]) -> Result<(), Error> {
            self.items
                .lock()
                .unwrap()
                .insert(key.into(), value.to_vec());
            Ok(())
        }
        fn delete(&self, key: &str) -> Result<(), Error> {
            self.items.lock().unwrap().remove(key);
            Ok(())
        }
    }
    fn account(name: &str) -> Account {
        let mut account = Account::new(name.into(), Provider::Tos);
        account.regions.push(Region {
            code: "cn-beijing".into(),
            enabled: true,
            endpoint: crate::default_endpoint(Provider::Tos, "cn-beijing"),
            discover: true,
        });
        account.buckets.push(Bucket {
            name: "example".into(),
            region: "cn-beijing".into(),
            manual: true,
        });
        account
    }

    #[test]
    fn compatible_discovery_uses_the_configured_endpoint_and_signing_region() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let open = || State::open(dir.path().join("db"), vault.clone()).unwrap();
        let state = open();
        let mut a = account("lab");
        a.provider = Provider::S3;
        a.s3_compatible = true;
        a.regions[0].code = "lab_1.eu".into();
        a.buckets.clear();
        a.regions[0].endpoint.clear();
        assert!(a.validate().is_err());
        a.regions[0].endpoint = "https://lab.example:9443".into();
        let saved = state.save(a, Some(example())).unwrap();
        let listed = ["", "elsewhere"]
            .into_iter()
            .enumerate()
            .map(|(i, code)| rummio_storage::RemoteBucket {
                name: format!("bucket-{i}"),
                region: code.into(),
            })
            .collect();
        state.discovered(saved, listed).unwrap();
        let restored = open().accounts().unwrap().remove(0);
        assert!(restored.s3_compatible);
        for name in ["bucket-0", "bucket-1"] {
            let target = restored.target(name).unwrap();
            assert_eq!(target.region, "lab_1.eu");
            assert_eq!(target.endpoint, "https://lab.example:9443");
        }
    }

    #[test]
    fn discovery_is_scoped_and_favorites_survive_restart_and_renames() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let path = dir.path().join("db");
        let state = State::open(path.clone(), vault.clone()).unwrap();
        let a = state.save(account("one"), Some(example())).unwrap();
        let b = state.save(account("two"), Some(example())).unwrap();
        let mut refreshed = state
            .discovered(
                a.clone(),
                [
                    ("example", "cn-beijing"),
                    ("other", "cn-beijing"),
                    ("hidden", "us-west-2"),
                    ("another", "us-west-2"),
                    ("invalid", "bad/region"),
                ]
                .into_iter()
                .map(|(name, region)| rummio_storage::RemoteBucket {
                    name: name.into(),
                    region: region.into(),
                })
                .collect(),
            )
            .unwrap();
        assert_eq!(refreshed.regions.len(), 2);
        assert_eq!(refreshed.regions[1].code, "us-west-2");
        assert!(!refreshed.regions[1].enabled);
        assert!(refreshed.target("hidden").is_err());
        assert_eq!(refreshed.buckets.len(), 2);
        assert!(refreshed.buckets[0].manual);
        let fav = super::super::Favorite {
            account: a.id.clone(),
            bucket: "example".into(),
            prefix: " 中文/+% /".into(),
        };
        let fav2 = super::super::Favorite {
            account: b.id,
            ..fav.clone()
        };
        state.set_favorite(fav.clone(), true).unwrap();
        state.set_favorite(fav2.clone(), true).unwrap();
        refreshed.name = "renamed".into();
        state.save(refreshed, None).unwrap();
        assert!(matches!(state.discovered(a, vec![]), Err(Error::Stale)));
        let reopened = State::open(path, vault).unwrap();
        assert_eq!(
            reopened.favorites().unwrap(),
            vec![fav.clone(), fav2.clone()]
        );
        reopened.set_favorite(fav, false).unwrap();
        assert_eq!(state.favorites().unwrap(), vec![fav2]);
    }

    fn example() -> Credentials {
        Credentials::new("test".into(), "fixture-only".into(), String::new()).unwrap()
    }

    #[tokio::test]
    async fn desktop_unlocks_once_across_accounts_buckets_and_rotation() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let open = || State::open(tmp.path().join("db"), vault.clone()).unwrap();
        let state = open();
        let mut a = account("first");
        a.buckets.push(Bucket {
            name: "second-bucket".into(),
            ..a.buckets[0].clone()
        });
        let a = state.save(a, Some(example())).unwrap();
        let b = state.save(account("second"), Some(example())).unwrap();
        let desktop = crate::Client::new(open());
        desktop.accounts().await.unwrap();
        assert_eq!(
            desktop
                .access_key_id(a.id.clone(), a.revision)
                .await
                .unwrap(),
            "test"
        );
        desktop.favorites().await.unwrap();
        desktop.catalog().await.unwrap();
        assert_eq!(vault.reads.load(Ordering::Relaxed), 0);

        let first = source_for(&a);
        let second = Source {
            bucket: a.buckets[1].name.clone(),
            ..first.clone()
        };
        let (one, two) = tokio::join!(
            desktop.store(first.clone(), Default::default()),
            desktop.store(second, Default::default())
        );
        one.unwrap();
        two.unwrap();
        let meter = crate::Meter::default();
        desktop.store(first.clone(), meter.clone()).await.unwrap();
        assert_eq!(meter.usage().operator_hits, 1);
        assert_eq!(vault.reads.load(Ordering::Relaxed), 1);
        desktop
            .store(source_for(&b), Default::default())
            .await
            .unwrap();
        assert_eq!(vault.reads.load(Ordering::Relaxed), 1);

        let updated = desktop.save(a, Some(example())).await.unwrap();
        assert!(matches!(
            desktop.store(first, Default::default()).await,
            Err(Error::Stale)
        ));
        let current = source_for(&updated);
        desktop
            .store(current.clone(), Default::default())
            .await
            .unwrap();
        assert_eq!(vault.reads.load(Ordering::Relaxed), 1);
        drop(desktop);
        let restarted = crate::Client::new(open());
        restarted.store(current, Default::default()).await.unwrap();
        assert_eq!(vault.reads.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn import_is_atomic_and_restart_only_reads_the_master_key() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let open = || State::open(tmp.path().join("db"), vault.clone()).unwrap();
        let state = open();
        let names = ["first".to_string(), "second".to_string()];
        let keys = names.each_ref().map(|name| {
            let mut a = account(name);
            a.revision = 1;
            let key = format!("{}/{}", a.id, uuid::Uuid::new_v4());
            state
                .db()
                .unwrap()
                .execute(
                    "INSERT INTO accounts(id, name, revision, config, credential_ref)
                 VALUES(?1, ?2, 1, ?3, ?4)",
                    params![a.id, a.name, serde_json::to_string(&a).unwrap(), key],
                )
                .unwrap();
            key
        });
        let bytes = serde_json::to_vec(&example()).unwrap();
        vault.write(&keys[0], &bytes).unwrap();
        assert!(state.import_keychain_accounts(&names).is_err());
        assert!(state.credentials(&keys[0]).is_err());
        vault.write(&keys[1], &bytes).unwrap();
        assert_eq!(state.import_keychain_accounts(&names).unwrap(), 2);
        assert_eq!(vault.items.lock().unwrap().len(), 3);
        for key in &keys {
            assert_eq!(vault.items.lock().unwrap().get(key), Some(&bytes));
        }
        let restarted = open();
        let before = vault.reads.load(Ordering::Relaxed);
        for account in restarted.accounts().unwrap() {
            assert_eq!(
                restarted
                    .access_key_id(account.id, account.revision)
                    .unwrap(),
                "test"
            );
        }
        assert_eq!(vault.reads.load(Ordering::Relaxed), before);
        assert_eq!(restarted.import_keychain_accounts(&names).unwrap(), 0);
        for key in &keys {
            assert!(restarted.credentials(key).unwrap() == example());
        }
        assert_eq!(vault.reads.load(Ordering::Relaxed), before + 1);
    }

    #[tokio::test]
    async fn account_edit_during_unlock_invalidates_pending_access() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let open = || State::open(tmp.path().join("db"), vault.clone()).unwrap();
        let editor = open();
        let mut a = editor.save(account("first"), Some(example())).unwrap();
        let source = source_for(&a);
        let client = crate::Client::new(open());
        *vault.on_read.lock().unwrap() = Some(Box::new(move || {
            a.name = "renamed".into();
            editor.save(a, None).unwrap();
        }));
        assert!(matches!(
            client.store(source, Default::default()).await,
            Err(Error::Stale)
        ));
        assert!(client.operators.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn denied_keychain_read_can_be_retried() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let open = || State::open(tmp.path().join("db"), vault.clone()).unwrap();
        let state = open();
        let source = source_for(&state.save(account("test"), Some(example())).unwrap());
        let keys = std::mem::take(&mut *vault.items.lock().unwrap());
        let client = crate::Client::new(open());
        let mut listing = client.browse(source.clone(), String::new(), Default::default());
        assert!(matches!(listing.next().await, Some(Err(Error::Unlock))));
        assert!(listing.next().await.is_none());
        assert_eq!(vault.reads.load(Ordering::Relaxed), 1);
        assert!(vault.items.lock().unwrap().is_empty());
        *vault.items.lock().unwrap() = keys;
        client.store(source, Default::default()).await.unwrap();
        assert_eq!(vault.reads.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn legacy_key_id_is_cached_on_demand_and_follows_credential_rotation() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let open = || State::open(tmp.path().join("db"), vault.clone()).unwrap();
        let state = open();
        let mut a = state.save(account("first"), Some(example())).unwrap();
        state
            .db()
            .unwrap()
            .execute("DROP TABLE account_key_ids", [])
            .unwrap();
        let restarted = open();
        restarted.accounts().unwrap();
        assert_eq!(vault.reads.load(Ordering::Relaxed), 0);
        assert_eq!(
            restarted.access_key_id(a.id.clone(), a.revision).unwrap(),
            "test"
        );
        assert_eq!(vault.reads.load(Ordering::Relaxed), 1);

        a.name = "renamed".into();
        let a = open().save(a, None).unwrap();
        assert_eq!(
            open().access_key_id(a.id.clone(), a.revision).unwrap(),
            "test"
        );
        let rotated =
            Credentials::new("new-id".into(), "new-secret".into(), "new-token".into()).unwrap();
        let updated = state.save(a.clone(), Some(rotated)).unwrap();
        assert!(matches!(
            open().access_key_id(a.id, a.revision),
            Err(Error::Stale)
        ));
        assert_eq!(
            open()
                .access_key_id(updated.id.clone(), updated.revision)
                .unwrap(),
            "new-id"
        );
        assert_eq!(vault.reads.load(Ordering::Relaxed), 1);

        // A rotation by an older build would leave the previous display copy behind.
        state
            .db()
            .unwrap()
            .execute(
                "UPDATE account_key_ids SET credential_ref='old', access_key_id='old-id'",
                [],
            )
            .unwrap();
        assert_eq!(
            open().access_key_id(updated.id, updated.revision).unwrap(),
            "new-id"
        );
        assert_eq!(vault.reads.load(Ordering::Relaxed), 2);

        let bytes = std::fs::read(tmp.path().join("db")).unwrap();
        let contents = String::from_utf8_lossy(&bytes);
        assert!(contents.contains("new-id"));
        assert!(!contents.contains("new-secret") && !contents.contains("new-token"));
    }

    #[test]
    fn restart_and_rotation_keep_same_bucket_accounts_separate() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("state.db");
        let vault = Arc::new(FakeVault::default());
        let state = State::open(file.clone(), vault.clone()).unwrap();
        let a = state.save(account("first"), Some(example())).unwrap();
        let b = state.save(account("second"), Some(example())).unwrap();
        let reopened = State::open(file.clone(), vault.clone()).unwrap();
        assert_eq!(reopened.accounts().unwrap(), vec![a.clone(), b.clone()]);
        let source = |a: &Account| Source {
            account: a.id.clone(),
            revision: a.revision,
            bucket: "example".into(),
        };
        let (_, old) = state.resolve(&source(&a)).unwrap();
        let (_, other) = state.resolve(&source(&b)).unwrap();
        assert_ne!(old, other);
        let updated = state.save(a.clone(), Some(example())).unwrap();
        assert!(matches!(state.resolve(&source(&a)), Err(Error::Stale)));
        assert!(matches!(state.save(a, Some(example())), Err(Error::Stale)));
        let (_, new) = state.resolve(&source(&updated)).unwrap();
        assert_ne!(new, old);
        assert!(state.credentials(&old).is_err());
        assert!(state.credentials(&new).is_ok());
        state.db().unwrap().execute(
            "UPDATE account_secrets SET sealed=(SELECT sealed FROM account_secrets WHERE account=?1)
             WHERE account=?2", params![b.id,updated.id]
        ).unwrap();
        assert!(matches!(state.credentials(&new), Err(Error::Credentials)));
        assert!(state.credentials(&other).is_ok());
        assert!(!String::from_utf8_lossy(&std::fs::read(file).unwrap()).contains("fixture-only"));
    }

    #[test]
    fn rotation_rejects_a_reference_owned_by_another_account() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let state = State::open(dir.path().join("db"), vault.clone()).unwrap();
        let first = state.save(account("one"), Some(example())).unwrap();
        state
            .db()
            .unwrap()
            .execute("UPDATE accounts SET credential_ref='other/key'", [])
            .unwrap();
        assert!(matches!(
            state.save(first, Some(example())),
            Err(Error::Stale)
        ));
        assert_eq!(vault.items.lock().unwrap().len(), 1);
    }

    #[test]
    fn failed_account_insert_leaves_no_orphaned_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let state = State::open(dir.path().join("db"), vault.clone()).unwrap();
        assert!(matches!(
            state.save(account("one"), None),
            Err(Error::Credentials)
        ));
        state.save(account("one"), Some(example())).unwrap();
        assert!(state.save(account("one"), Some(example())).is_err());
        assert_eq!(
            state
                .db()
                .unwrap()
                .query_row("SELECT count(*) FROM account_secrets", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    #[tokio::test]
    async fn two_clients_share_concurrency_and_daily_limits() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("db");
        let vault = Arc::new(FakeVault::default());
        let state = State::open(file.clone(), vault.clone()).unwrap();
        let a = state.save(account("test"), Some(example())).unwrap();
        let client = crate::Client::new(state.clone());
        let (_, token) = client
            .grant(source_for(&a), "allowed/".into(), "test".into())
            .await
            .unwrap();
        let hash = Sha256::digest(token.as_bytes());
        let second = State::open(file, vault).unwrap();
        let _one = state.claim(&hash, "allowed/").unwrap();
        let _two = second.claim(&hash, "allowed/data").unwrap();
        assert!(matches!(state.claim(&hash, "allowed/"), Err(Error::Budget)));
        state
            .db()
            .unwrap()
            .execute("UPDATE leases SET expires=0", [])
            .unwrap();
        state
            .db()
            .unwrap()
            .execute("UPDATE grants SET calls=1000", [])
            .unwrap();
        assert!(matches!(
            second.claim(&hash, "allowed/"),
            Err(Error::Budget)
        ));
        state
            .db()
            .unwrap()
            .execute("UPDATE grants SET calls=0,reserved=268435456", [])
            .unwrap();
        assert!(matches!(
            second.claim(&hash, "allowed/"),
            Err(Error::Budget)
        ));
    }

    #[test]
    fn catalog_migrates_existing_tables_and_remembers_formats_without_suffixes() {
        use crate::{Format, catalog::Change::Register};
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let open = || State::open(dir.path().join("db"), vault.clone()).unwrap();
        let state = open();
        let src = source_for(&state.save(account("test"), Some(example())).unwrap());
        let db = state.db().unwrap();
        db.execute_batch("DROP TABLE tables;
            CREATE TABLE tables(id INTEGER PRIMARY KEY AUTOINCREMENT, namespace_id INTEGER, name TEXT,
                format TEXT CHECK(format IN ('Lance','Iceberg')), connection_id TEXT,bucket TEXT,location TEXT);
            PRAGMA user_version=0;").unwrap();
        db.execute(
            "INSERT INTO tables VALUES(15,NULL,'existing','Lance',?1,?2,'existing.lance/')",
            params![src.account, src.bucket],
        )
        .unwrap();
        drop(db);
        let state = open();
        for (name, key, format) in [
            ("a", "data/", Format::Lance),
            ("b", "data/chunk", Format::LanceFile),
            ("c", "data/stats.lance", Format::Parquet),
        ] {
            state
                .change(Register(vec![name.into()], src.clone(), key.into(), format))
                .unwrap();
        }
        for (key, format) in [
            ("data", Format::Lance),
            ("data/", Format::LanceFile),
            ("data/", Format::Parquet),
            ("bad/../x", Format::Parquet),
        ] {
            assert!(
                state
                    .change(Register(
                        vec!["invalid".into()],
                        src.clone(),
                        key.into(),
                        format
                    ))
                    .is_err()
            );
        }
        let entries = open().catalog().unwrap();
        assert_eq!(entries[3].id, crate::catalog::Node::Table(15));
        assert_eq!(
            entries
                .iter()
                .map(|e| e.table.as_ref().unwrap().format)
                .collect::<Vec<_>>(),
            [
                Format::Lance,
                Format::LanceFile,
                Format::Parquet,
                Format::Lance
            ]
        );
    }

    #[tokio::test]
    async fn catalog_preserves_bindings_and_rejects_cycles_and_conflicts() {
        use crate::{
            Client,
            catalog::{Change::*, Node},
        };
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(FakeVault::default());
        let open = || State::open(dir.path().join("db"), vault.clone()).unwrap();
        let state = open();
        let account_a = state.save(account("alpha"), Some(example())).unwrap();
        let account_b = state.save(account("beta"), Some(example())).unwrap();
        let src = source_for(&account_a);
        let path = |s: &str| s.split('/').map(str::to_owned).collect::<Vec<_>>();
        state.change(Group(path("team"))).unwrap();
        let group = state.catalog().unwrap()[0].id;
        assert!(matches!(group, Node::Group(_)));
        state.change(Group(path("team/train"))).unwrap();
        assert!(matches!(
            state.change(Group(path("team"))),
            Err(Error::CatalogConflict)
        ));
        assert!(matches!(
            state.change(Move(group, path("team/train/loop"))),
            Err(Error::CatalogCycle)
        ));
        assert!(matches!(
            state.change(Remove(group)),
            Err(Error::CatalogOccupied)
        ));
        use crate::Format;
        let add = |s: &str, source: Source, k: &str, format| {
            state.change(Register(path(s), source, k.into(), format))
        };
        add("team/train/a", src.clone(), "owned/a.lance/", Format::Lance).unwrap();
        assert!(matches!(
            state.change(Group(path("team/train/a"))),
            Err(Error::CatalogConflict)
        ));
        add(
            "team/train/b",
            source_for(&account_b),
            "owned/a.lance/",
            Format::Lance,
        )
        .unwrap();
        add(
            "team/train/shared",
            src.clone(),
            "owned/metadata/1.metadata.json",
            Format::Iceberg,
        )
        .unwrap();
        add(
            "team/train/out",
            src.clone(),
            "owned2/a.lance/",
            Format::Lance,
        )
        .unwrap();
        let table = state
            .catalog()
            .unwrap()
            .into_iter()
            .find(|r| r.path == path("team/train/a"))
            .unwrap()
            .id;
        state.change(Move(table, path("team/renamed"))).unwrap();
        state.change(Move(group, path("project"))).unwrap();
        drop(state);
        let client = Client::new(open());
        let (_, token) = client
            .grant_with_preview(src.clone(), "owned/".into(), "reader".into())
            .await
            .unwrap();
        let agent = client.agent(&token);
        let tables = agent.tables().await.unwrap();
        assert_eq!(tables.len(), 2);
        let first = tables.iter().find(|t| t.name == "renamed").unwrap();
        assert_eq!(first.namespace, path("project"));
        assert_eq!(first.source, src);
        assert!(first.tracking);
        assert!(!tables.iter().find(|t| t.name == "shared").unwrap().tracking);
        let (_, token) = client
            .grant(src.clone(), "owned/".into(), "list".into())
            .await
            .unwrap();
        assert!(matches!(
            client.agent(&token).tables().await,
            Err(Error::Forbidden)
        ));
        let (_, token) = client
            .grant_with_preview(src, "owned/metadata/".into(), "narrow".into())
            .await
            .unwrap();
        assert!(client.agent(&token).tables().await.unwrap().is_empty());
        client.change_catalog(Remove(table)).await.unwrap();
        assert_eq!(agent.tables().await.unwrap().len(), 1);
        assert!(matches!(
            agent.table(&path("project"), "renamed").await,
            Err(Error::Forbidden)
        ));
    }
    fn source_for(a: &Account) -> Source {
        Source {
            account: a.id.clone(),
            revision: a.revision,
            bucket: a.buckets[0].name.clone(),
        }
    }

    #[tokio::test]
    async fn grants_are_bound_to_the_original_account_and_are_revocable() {
        use crate::Client;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("db");
        let vault = Arc::new(FakeVault::default());
        let state = State::open(file.clone(), vault.clone()).unwrap();
        let a = state.save(account("one"), Some(example())).unwrap();
        let b = state.save(account("two"), Some(example())).unwrap();
        let desktop = Client::new(state.clone());
        let other = Client::new(State::open(file, vault).unwrap());
        assert!(
            desktop
                .grant(source_for(&a), "a".into(), "agent".into())
                .await
                .is_err()
        );
        let (g, token) = desktop
            .grant(source_for(&a), "a/".into(), "agent".into())
            .await
            .unwrap();
        let agent = other.agent(&token);
        assert_eq!(agent.location().await.unwrap(), g);
        assert_ne!(agent.location().await.unwrap().account, b.name);
        assert!(matches!(
            other.agent("wrong").location().await,
            Err(Error::Forbidden)
        ));
        for path in ["", "b/", "ab/", "a/../b", "a//b", "/a/"] {
            assert!(matches!(
                agent.stat(path.into()).await,
                Err(Error::Forbidden)
            ));
        }
        assert!(matches!(
            agent.list("a/".into(), None, 101).await,
            Err(Error::Budget)
        ));
        assert!(matches!(
            agent.list("a/".into(), Some("unknown".into()), 1).await,
            Err(Error::Cursor)
        ));
        desktop.revoke(g.id).await.unwrap();
        assert!(matches!(agent.location().await, Err(Error::Forbidden)));
        let (_, new_token) = desktop
            .grant(source_for(&a), "a/".into(), "agent".into())
            .await
            .unwrap();
        state.save(a, Some(example())).unwrap();
        assert!(matches!(
            other.agent(&new_token).location().await,
            Err(Error::Forbidden)
        ));
    }

    #[tokio::test]
    #[ignore = "requires explicit credentials and a nonempty TOS folder"]
    async fn authorized_live_listing_and_stat() {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(dir.path().join("db"), Arc::new(FakeVault::default())).unwrap();
        let var = |key| std::env::var(key).expect("test settings");
        let creds =
            Credentials::new(var("RUMMIO_TEST_AK"), var("RUMMIO_TEST_SK"), String::new()).unwrap();
        let mut a = account("integration");
        a.regions[0].code = var("RUMMIO_TEST_REGION");
        a.regions[0].endpoint = crate::default_endpoint(a.provider, &a.regions[0].code);
        a.buckets[0].region = a.regions[0].code.clone();
        a.buckets[0].name = var("RUMMIO_TEST_BUCKET");
        let a = state.save(a, Some(creds)).unwrap();
        let client = crate::Client::new(state);
        let prefix = var("RUMMIO_TEST_PREFIX");
        let (grant, token) = client
            .grant(source_for(&a), prefix.clone(), "test".into())
            .await
            .unwrap();
        let agent = client.agent(&token);
        let first = agent.list(prefix.clone(), None, 1).await.unwrap();
        assert_eq!(first.objects.len(), 1);
        let second = agent.list(prefix.clone(), first.cursor, 1).await.unwrap();
        assert_eq!(second.objects.len(), 1);
        let row = &second.objects[0];
        let props = agent.stat(format!("{prefix}{}", row.name)).await.unwrap();
        assert_eq!(row.size, Some(props.size));
        client.revoke(grant.id).await.unwrap();
        assert!(matches!(
            agent.list(prefix, None, 1).await,
            Err(Error::Forbidden)
        ));
    }
    #[cfg(feature = "parquet")]
    fn live_fixture() -> (tempfile::TempDir, crate::Client, crate::Account, String) {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(dir.path().join("db"), Arc::new(FakeVault::default())).unwrap();
        let var = |key| std::env::var(key).expect("test settings");
        let creds =
            Credentials::new(var("RUMMIO_TEST_AK"), var("RUMMIO_TEST_SK"), String::new()).unwrap();
        let mut a = account("integration");
        a.regions[0].code = var("RUMMIO_TEST_REGION");
        a.regions[0].endpoint = crate::default_endpoint(a.provider, &a.regions[0].code);
        a.buckets[0].region = a.regions[0].code.clone();
        a.buckets[0].name = var("RUMMIO_TEST_BUCKET");
        let a = state.save(a, Some(creds)).unwrap();
        let client = crate::Client::new(state);
        let key = var("RUMMIO_TEST_PREFIX");

        (dir, client, a, key)
    }
    #[cfg(all(feature = "iceberg", feature = "lance"))]
    #[tokio::test]
    #[ignore = "requires read access to an isolated test dataset or metadata file"]
    async fn live_catalog() {
        use crate::{Meter, catalog::Change, preview};
        let (_dir, client, a, key) = live_fixture();
        let source = source_for(&a);
        let meter = Meter::default();
        let detected = client
            .detect(source.clone(), &key, meter.clone())
            .await
            .unwrap();
        eprintln!("Detected {detected:?}, {:?}", meter.usage());
        let (key, format) = match detected {
            crate::Detection::Identified(format) => (key, format),
            crate::Detection::IcebergMetadata(key) => (key, crate::Format::Iceberg),
            _ => panic!("expected a single format"),
        };
        let namespace = vec!["team".to_owned(), "samples".to_owned()];
        client
            .change_catalog(Change::Group(namespace[..1].to_vec()))
            .await
            .unwrap();
        client
            .change_catalog(Change::Group(namespace.clone()))
            .await
            .unwrap();
        let mut path = namespace.clone();
        path.push("demo".to_owned());
        client
            .change_catalog(Change::Register(path, source.clone(), key.clone(), format))
            .await
            .unwrap();
        let root = match format {
            crate::Format::LanceFile | crate::Format::Parquet => key
                .rsplit_once('/')
                .map(|(parent, _)| format!("{parent}/"))
                .unwrap_or_default(),
            _ => format.root(&key).unwrap().to_owned(),
        };
        let (grant, token) = client
            .grant_with_preview(source.clone(), root, "qa".into())
            .await
            .unwrap();
        let agent = client.agent(&token);
        let desktop = client
            .preview(
                source,
                &key,
                Some(format),
                preview::Request::default(),
                Meter::default(),
            )
            .await
            .unwrap();
        if matches!(format, crate::Format::LanceFile | crate::Format::Parquet) {
            let standalone = agent
                .preview_file(key.clone(), Default::default())
                .await
                .unwrap();
            assert_eq!(desktop.rows, standalone.rows);
        }
        let mcp = agent
            .sample(
                &namespace,
                "demo",
                preview::Request {
                    version: Some(desktop.version.clone()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(desktop.version, mcp.version);
        assert_eq!(desktop.rows, mcp.rows);
        assert_eq!(desktop.details, mcp.details);
        client.revoke(grant.id).await.unwrap();
        assert!(matches!(
            agent.sample(&namespace, "demo", Default::default()).await,
            Err(Error::Forbidden)
        ));
    }
    #[cfg(feature = "iceberg")]
    #[tokio::test]
    #[ignore = "requires a fixed Iceberg fixture with id 3 deleted and an optional append"]
    async fn live_iceberg() {
        use crate::{Meter, preview};
        let (_dir, client, a, key) = live_fixture();
        let mut version = None;
        let mut ids = vec![];
        for offset in [0, 100, 200] {
            let meter = Meter::limited(preview::MAX_BYTES);
            let p = client
                .preview(
                    source_for(&a),
                    &key,
                    Some(crate::Format::Iceberg),
                    preview::Request {
                        offset,
                        columns: vec![0, 1],
                        version: version.clone(),
                    },
                    meter.clone(),
                )
                .await
                .unwrap();
            assert_eq!(p.exact, offset == 200);
            assert!(p.details[0].starts_with("Fixed metadata"));
            eprintln!("{} rows · {:?}", p.rows.len(), meter.usage());
            assert_eq!(meter.usage().lists, 0);
            for row in p.rows {
                let id = row[0].parse::<usize>().unwrap();
                assert_eq!(row[1], format!("r{id}"));
                ids.push(id);
            }
            version = Some(p.version);
        }
        assert!(matches!(ids.len(), 239 | 249));
        ids.sort_unstable();
        assert_eq!(
            ids,
            (0..ids.len() + 1).filter(|i| *i != 3).collect::<Vec<_>>()
        );
        assert!(matches!(
            client
                .preview(
                    source_for(&a),
                    &key,
                    Some(crate::Format::Iceberg),
                    preview::Request {
                        version: Some("different".into()),
                        ..Default::default()
                    },
                    Meter::default()
                )
                .await,
            Err(Error::Preview(preview::Error::Changed))
        ));
    }
    #[cfg(feature = "lance")]
    #[tokio::test]
    #[ignore = "requires a Lance fixture with one deletion, an index and an optional append"]
    async fn live_lance() {
        use crate::{Meter, preview};
        let (_dir, client, a, key) = live_fixture();
        let physical = !key.ends_with('/');
        let mut version = None;
        for offset in [0, 100, 200] {
            let meter = Meter::limited(preview::MAX_BYTES);
            let p = client
                .preview(
                    source_for(&a),
                    &key,
                    Some(if physical {
                        crate::Format::LanceFile
                    } else {
                        crate::Format::Lance
                    }),
                    preview::Request {
                        offset,
                        columns: vec![0, 1],
                        version: version.clone(),
                    },
                    meter.clone(),
                )
                .await
                .unwrap();
            eprintln!(
                "page {offset} · {} rows · {:?} · {:?}",
                p.total,
                p.details,
                meter.usage()
            );
            if physical {
                assert_eq!(p.total, 240)
            } else {
                assert!(p.details.iter().any(|d| d.contains("1/")));
                assert_eq!(p.total, if p.version == "3" { 239 } else { 249 });
            }
            for (i, row) in p.rows.iter().enumerate() {
                let id = offset + i + usize::from(!physical && offset + i >= 3);
                assert_eq!(row[0], id.to_string());
                assert_eq!(row[1], format!("r{id}"));
            }
            version = Some(p.version);
        }
        if !physical {
            let old = client
                .preview(
                    source_for(&a),
                    &key,
                    Some(if physical {
                        crate::Format::LanceFile
                    } else {
                        crate::Format::Lance
                    }),
                    preview::Request {
                        offset: 100,
                        columns: vec![0],
                        version: Some("3".into()),
                    },
                    Meter::default(),
                )
                .await
                .unwrap();
            assert_eq!(old.total, 239);
            assert_eq!(old.rows[0][0], "101");
        }
    }

    #[cfg(feature = "parquet")]
    #[tokio::test]
    #[ignore = "requires a TOS fixture with id, score, category and payload columns"]
    async fn live_parquet() {
        use crate::{Meter, preview};
        let (_dir, client, a, key) = live_fixture();
        let mut version = None;
        for offset in [0, 0, 100, 8150] {
            let meter = Meter::limited(preview::MAX_BYTES);
            let p = client
                .preview(
                    source_for(&a),
                    &key,
                    Some(crate::Format::Parquet),
                    preview::Request {
                        offset,
                        version: version.clone(),
                        columns: vec![0, 1, 2],
                    },
                    meter.clone(),
                )
                .await
                .unwrap();
            assert_eq!(p.rows.len(), 100);
            assert_eq!(p.rows[0][0], offset.to_string());
            assert_eq!(p.rows[99][0], (offset + 99).to_string());
            assert_eq!(p.rows[0].len(), 3);
            assert!(meter.usage().bytes < 1_000_000);
            assert_eq!(meter.usage().heads, 1);
            assert_eq!(meter.ranges().len() as u64, meter.usage().gets);
            println!("offset={offset} {:?} {:?}", meter.usage(), meter.ranges());
            version = Some(p.version);
        }
        let meter = Meter::limited(preview::MAX_BYTES);
        let p = client
            .preview(
                source_for(&a),
                &key,
                Some(crate::Format::Parquet),
                preview::Request {
                    columns: vec![3],
                    offset: 0,
                    version,
                },
                meter.clone(),
            )
            .await
            .unwrap();
        assert_eq!(p.rows[0][0], "[binary]");
        println!("wide {:?} {:?}", meter.usage(), meter.ranges());
        let meter = Meter::limited(preview::MAX_BYTES);
        let result = client
            .preview(
                source_for(&a),
                &key,
                Some(crate::Format::Parquet),
                preview::Request {
                    columns: vec![0],
                    offset: 100,
                    version: Some("changed".into()),
                },
                meter.clone(),
            )
            .await;
        assert!(matches!(
            result,
            Err(Error::Preview(preview::Error::Changed))
        ));
        assert_eq!(meter.usage().gets, 0);
    }
}
