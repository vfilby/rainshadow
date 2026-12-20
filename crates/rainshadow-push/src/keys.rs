//! The relay's keys (SPEC §8.9): a small JSON file of 32-byte seeds. The HPKE keys open
//! caps; the VAPID key (one, optional) signs Web Push requests.
//!
//! Clients seal caps to the newest key (highest `key_id`). A key stays in the file until
//! every cap sealed to it has expired (`CAP_LIFETIME_MS` after the next key was added),
//! then `rainshadow-push key retire` removes it. `rainshadow-push key vapid` adds the VAPID
//! key; Android builds pin its public half, so it is never rotated casually.

use std::path::Path;

use anyhow::{Context, bail};
use rainshadow_proto::b64::{self, B64};
use rainshadow_proto::wake::{KeyPair, RelayKey};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub struct KeyFile {
    pub keys: Vec<KeyEntry>,
    /// Base64url P-256 scalar: the VAPID key (RFC 8292). Secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vapid: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct KeyEntry {
    pub key_id: u8,
    /// Base64url seed. Secret.
    pub seed: String,
    pub created_ms: u64,
}

/// Loaded keys, ready to open caps.
pub struct RelayKeys {
    keys: Vec<(u8, KeyPair)>,
    vapid: Option<[u8; 32]>,
}

impl RelayKeys {
    pub fn new(keys: Vec<(u8, KeyPair)>) -> Self {
        Self { keys, vapid: None }
    }

    pub fn with_vapid(mut self, seed: [u8; 32]) -> Self {
        self.vapid = Some(seed);
        self
    }

    /// The VAPID seed, when the file has one.
    pub fn vapid_seed(&self) -> Option<&[u8; 32]> {
        self.vapid.as_ref()
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let file = KeyFile::read(path)?;
        if file.keys.is_empty() {
            bail!(
                "{} holds no keys; run `rainshadow-push key new --keys {}`",
                path.display(),
                path.display()
            );
        }
        let mut keys = Vec::new();
        for k in file.keys {
            let seed: [u8; 32] = b64::decode_array(&k.seed)
                .map_err(|_| anyhow::anyhow!("key {} in {}: bad seed", k.key_id, path.display()))?;
            keys.push((k.key_id, KeyPair::from_seed(seed)));
        }
        let vapid = match &file.vapid {
            Some(v) => Some(
                b64::decode_array(v).map_err(|_| anyhow::anyhow!("vapid in {}: bad seed", path.display()))?,
            ),
            None => None,
        };
        Ok(Self { keys, vapid })
    }

    pub fn get(&self, key_id: u8) -> Option<&KeyPair> {
        self.keys
            .iter()
            .find(|(id, _)| *id == key_id)
            .map(|(_, k)| k)
    }

    pub fn public(&self) -> Vec<RelayKey> {
        let mut v: Vec<RelayKey> = self
            .keys
            .iter()
            .map(|(id, k)| RelayKey {
                key_id: *id,
                public_key: B64(k.public_key()),
            })
            .collect();
        v.sort_by_key(|k| k.key_id);
        v
    }
}

impl KeyFile {
    /// Add a VAPID key if the file has none. Returns whether one was added.
    pub fn ensure_vapid(&mut self) -> bool {
        if self.vapid.is_some() {
            return false;
        }
        self.vapid = Some(b64::encode(&crate::webpush::new_vapid_seed()));
        true
    }

    pub fn read(path: &Path) -> anyhow::Result<Self> {
        let s = std::fs::read_to_string(path)
            .with_context(|| format!("reading relay keys {}", path.display()))?;
        serde_json::from_str(&s).with_context(|| format!("parsing {}", path.display()))
    }

    /// Read, or an empty file if it doesn't exist yet.
    pub fn read_or_default(path: &Path) -> anyhow::Result<Self> {
        if path.exists() {
            Self::read(path)
        } else {
            Ok(Self::default())
        }
    }

    /// Write atomically, owner-only.
    pub fn write(&self, path: &Path) -> anyhow::Result<()> {
        let tmp = path.with_extension("tmp");
        let json = serde_json::to_string_pretty(self)?;
        {
            use std::io::Write;
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o
                .open(&tmp)
                .with_context(|| format!("writing {}", tmp.display()))?;
            f.write_all(json.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Add a fresh key with the next ID; returns its ID.
    pub fn add(&mut self, now_ms: u64) -> anyhow::Result<u8> {
        let next = match self.keys.iter().map(|k| k.key_id).max() {
            None => 0,
            Some(255) => bail!("key IDs exhausted; retire old keys first"),
            Some(m) => m + 1,
        };
        let kp = KeyPair::generate();
        self.keys.push(KeyEntry {
            key_id: next,
            seed: b64::encode(kp.seed()),
            created_ms: now_ms,
        });
        Ok(next)
    }

    pub fn retire(&mut self, key_id: u8) -> anyhow::Result<()> {
        let before = self.keys.len();
        self.keys.retain(|k| k.key_id != key_id);
        if self.keys.len() == before {
            bail!("no key {key_id}");
        }
        if self.keys.is_empty() {
            bail!("refusing to retire the last key");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_write_load_retire() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("keys.json");
        let mut f = KeyFile::read_or_default(&p).unwrap();
        assert_eq!(f.add(1).unwrap(), 0);
        assert_eq!(f.add(2).unwrap(), 1);
        f.write(&p).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let k = RelayKeys::load(&p).unwrap();
        assert_eq!(k.public().len(), 2);
        assert!(k.get(1).is_some());
        let mut f = KeyFile::read(&p).unwrap();
        f.retire(0).unwrap();
        assert!(f.retire(1).is_err());
        assert!(f.retire(9).is_err());
    }
}
