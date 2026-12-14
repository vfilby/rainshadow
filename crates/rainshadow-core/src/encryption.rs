//! Engine side of encryption at rest (SPEC §9.1): turning it on and off, changing the
//! passcode and the Keychain wrapping while the client runs. The engine holds the data-dir
//! lock and the engine mutex, so nothing else writes the dir meanwhile. Crypto and file
//! formats are in `atrest`.

use crate::api::{ClientError, Result};
use crate::atrest::{self, AtRest, DataKey, KdfParams};

use super::Engine;

impl Engine {
    pub fn encryption_status(&self) -> Result<AtRest> {
        atrest::inspect_locked(&self.paths.dir)
    }

    /// Whatever a migration left on disk is the truth: use `candidate` if the dir is now
    /// encrypted with it, no key if it is plaintext. `outcome` is the migration's own result.
    ///
    /// If the disk can't be read that way (recovery failed, or neither key opens it), the
    /// engine's key may no longer match the files, so the store is poisoned: every save is
    /// refused until a restart, whose `Client::open` recovers again (SPEC §9.1). Saving on
    /// would write files in the old format beside a committed `migration.json`, and the next
    /// open would replace them with the older `.migrating` copies.
    fn follow_disk(&mut self, outcome: Result<()>, candidate: Option<DataKey>) -> Result<()> {
        match Self::key_on_disk(&self.paths.dir, candidate) {
            Ok(key) => {
                // #28: rollback counters (and the record outside the dir) follow the disk.
                let anchor = self.cfg.at_rest_anchor.clone();
                let followed = match &key {
                    Some(k) => atrest::Rollback::open(&self.paths.dir, k, anchor).map(|rb| Some(std::sync::Mutex::new(rb))),
                    None => atrest::anchor_forget(&self.paths.dir, anchor.as_deref()).map(|()| None),
                };
                self.paths.key = key;
                match followed {
                    Ok(rb) => self.paths.rollback = rb,
                    Err(e) => {
                        self.paths.rollback = None;
                        return outcome.and(Err(e));
                    }
                }
                outcome
            }
            Err(e) => {
                self.paths.poisoned = true;
                let what = match outcome {
                    Ok(()) => e.to_string(),
                    Err(o) => format!("{o}; recovering from that failed too: {e}"),
                };
                Err(ClientError::Storage(format!(
                    "{what}. Nothing more is saved to disk until you restart the client, \
                     which finishes or undoes the change"
                )))
            }
        }
    }

    fn key_on_disk(dir: &std::path::Path, candidate: Option<DataKey>) -> Result<Option<DataKey>> {
        atrest::recover(dir)?;
        if atrest::check_key(dir, None).is_ok() {
            return Ok(None);
        }
        if let Some(k) = candidate
            && atrest::check_key(dir, Some(&k)).is_ok()
        {
            return Ok(Some(k));
        }
        Err(ClientError::Storage(
            "the data dir opens with neither the old key nor the new one".into(),
        ))
    }

    /// Encrypt the data dir: save everything, then rewrite it under a new data key.
    pub fn enable_encryption(&mut self, passcode: &str, params: KdfParams) -> Result<()> {
        if self.paths.key.is_some() {
            return Err(ClientError::Invalid(
                "the data dir is already encrypted".into(),
            ));
        }
        atrest::check_new_passcode(passcode)?;
        self.dirty = true;
        self.save()?;
        let dek = atrest::new_key();
        let r = atrest::enable_with(&self.paths.dir, &dek, passcode, params);
        self.follow_disk(r, Some(dek))
    }

    /// Decrypt the data dir back to plaintext (needs the passcode). Returns the Keychain
    /// account that unlocked it, if any, for the caller to delete.
    pub fn disable_encryption(&mut self, passcode: &str) -> Result<Option<String>> {
        let Some(key) = self.paths.key.clone() else {
            return Err(ClientError::Invalid("the data dir isn't encrypted".into()));
        };
        self.dirty = true;
        self.save()?;
        // A plaintext dir is expected from here on, even if this is interrupted (#28).
        atrest::anchor_disabling(&self.paths.dir, self.cfg.at_rest_anchor.as_deref())?;
        let r = atrest::disable(&self.paths.dir, &key, passcode);
        let account = r.as_ref().ok().cloned().flatten();
        self.follow_disk(r.map(|_| ()), Some(key))?;
        Ok(account)
    }

    pub fn change_passcode(&mut self, old: &str, new: &str, params: KdfParams) -> Result<()> {
        let key = self.key()?;
        atrest::change_passcode(&self.paths.dir, &key, old, new, params)
    }

    pub fn add_keychain_unlock(
        &mut self,
        store: impl FnOnce(&str, &[u8; 32]) -> std::result::Result<(), String>,
    ) -> Result<Option<String>> {
        let key = self.key()?;
        atrest::add_keychain(&self.paths.dir, &key, store)
    }

    pub fn remove_keychain_unlock(&mut self) -> Result<Option<String>> {
        self.key()?;
        atrest::remove_keychain(&self.paths.dir)
    }

    fn key(&self) -> Result<DataKey> {
        self.paths
            .key
            .clone()
            .ok_or_else(|| ClientError::Invalid("the data dir isn't encrypted".into()))
    }
}
