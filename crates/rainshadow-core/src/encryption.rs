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
    /// encrypted with it, no key if it is plaintext.
    fn follow_disk(&mut self, candidate: Option<DataKey>) -> Result<()> {
        atrest::recover(&self.paths.dir)?;
        if atrest::check_key(&self.paths.dir, None).is_ok() {
            self.paths.key = None;
        } else if let Some(k) = candidate
            && atrest::check_key(&self.paths.dir, Some(&k)).is_ok()
        {
            self.paths.key = Some(k);
        }
        Ok(())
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
        let f = self.follow_disk(Some(dek));
        r.and(f)
    }

    /// Decrypt the data dir back to plaintext (needs the passcode). Returns the Keychain
    /// account that unlocked it, if any, for the caller to delete.
    pub fn disable_encryption(&mut self, passcode: &str) -> Result<Option<String>> {
        let Some(key) = self.paths.key.clone() else {
            return Err(ClientError::Invalid("the data dir isn't encrypted".into()));
        };
        self.dirty = true;
        self.save()?;
        let r = atrest::disable(&self.paths.dir, &key, passcode);
        let f = self.follow_disk(Some(key));
        let account = r?;
        f.map(|_| account)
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
