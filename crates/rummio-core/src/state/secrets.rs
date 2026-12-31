//! One Keychain item per local database. Account credentials are sealed independently.
use super::{Error, State};
use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Payload},
};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use std::sync::{Arc, Mutex, OnceLock};
use zeroize::Zeroizing;

type Attempt = OnceLock<Result<Arc<Aes256Gcm>, Error>>;

#[derive(Default)]
pub(super) struct Session {
    attempt: Mutex<Arc<Attempt>>,
}

impl State {
    pub(super) fn unlocked(&self) -> bool {
        matches!(self.session.attempt.lock().unwrap().get(), Some(Ok(_)))
    }

    fn unlock(&self) -> Result<Arc<Aes256Gcm>, Error> {
        let attempt = self.session.attempt.lock().unwrap().clone();
        let result = attempt.get_or_init(|| self.load_key().map(Arc::new));
        if let Ok(cipher) = result {
            return Ok(cipher.clone());
        }
        // Waiters share a cancelled prompt. A later action can retry.
        let mut current = self.session.attempt.lock().unwrap();
        if Arc::ptr_eq(&attempt, &current) {
            *current = Arc::default();
        }
        Err(Error::Unlock)
    }

    fn load_key(&self) -> Result<Aes256Gcm, Error> {
        let mut db = self.db()?;
        // Serialize first creation across processes. Release the database lock
        // before requesting access to an existing Keychain item.
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id: Option<String> = tx
            .query_row("SELECT id FROM vault_key", [], |r| r.get(0))
            .optional()?;
        let bytes = if let Some(id) = id {
            tx.commit()?;
            let id = uuid::Uuid::parse_str(&id).map_err(|_| Error::Unlock)?;
            self.vault.read(&format!("master/{id}"))?
        } else {
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM account_secrets)", [], |r| {
                r.get::<_, bool>(0)
            })? {
                return Err(Error::Unlock);
            }
            let id = uuid::Uuid::new_v4().to_string();
            let key = format!("master/{id}");
            let mut bytes = Zeroizing::new(vec![0; 32]);
            getrandom::fill(&mut bytes).map_err(|_| Error::Unlock)?;
            tx.execute("INSERT INTO vault_key(id) VALUES(?1)", [&id])?;
            self.vault.write(&key, &bytes)?;
            if let Err(e) = tx.commit() {
                let _ = self.vault.delete(&key);
                return Err(e.into());
            }
            bytes
        };
        Aes256Gcm::new_from_slice(&bytes).map_err(|_| Error::Unlock)
    }

    pub(super) fn seal(&self, reference: &str, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|_| Error::Credentials)?;
        let encrypted = self
            .unlock()?
            .encrypt(
                &nonce.into(),
                Payload {
                    msg: plaintext,
                    aad: reference.as_bytes(),
                },
            )
            .map_err(|_| Error::Credentials)?;
        Ok([nonce.as_slice(), &encrypted].concat())
    }

    pub(super) fn unseal(
        &self,
        reference: &str,
        sealed: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, Error> {
        let (nonce, encrypted) = sealed.split_at_checked(12).ok_or(Error::Credentials)?;
        self.unlock()?
            .decrypt(
                nonce.try_into().map_err(|_| Error::Credentials)?,
                Payload {
                    msg: encrypted,
                    aad: reference.as_bytes(),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| Error::Credentials)
    }

    /// Explicit, all-or-nothing import. Leave the original Keychain items intact.
    pub fn import_keychain_accounts(&self, names: &[String]) -> Result<usize, Error> {
        if names.is_empty() {
            return Err(Error::InvalidAccount);
        }
        let mut db = self.db()?;
        let mut pending = Vec::new();
        for name in names {
            let (account, reference, imported): (String, String, bool) = db.query_row(
                "SELECT id, credential_ref, EXISTS(SELECT 1 FROM account_secrets WHERE account=accounts.id)
                 FROM accounts WHERE name=?1", [name], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
            )?;
            let (owner, item) = reference.split_once('/').ok_or(Error::InvalidAccount)?;
            if owner != account
                || uuid::Uuid::parse_str(owner).is_err()
                || uuid::Uuid::parse_str(item).is_err()
            {
                return Err(Error::InvalidAccount);
            }
            if imported {
                self.credentials(&reference)?;
                continue;
            }
            let bytes = self.vault.read(&reference)?;
            let credentials: super::Credentials =
                serde_json::from_slice(&bytes).map_err(|_| Error::Credentials)?;
            let sealed = self.seal(&reference, &bytes)?;
            if self.unseal(&reference, &sealed)? != bytes {
                return Err(Error::Credentials);
            }
            pending.push((
                account,
                reference,
                sealed,
                credentials.access_key_id().to_owned(),
            ));
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (account, reference, sealed, access_key_id) in &pending {
            if tx.execute(
                "INSERT INTO account_secrets(account, sealed)
                 SELECT id, ?3 FROM accounts WHERE id=?1 AND credential_ref=?2",
                params![account, reference, sealed],
            )? != 1
            {
                return Err(Error::Stale);
            }
            Self::store_key_id(&tx, account, reference, access_key_id)?;
        }
        tx.commit()?;
        Ok(pending.len())
    }
}
