//! OpenMLS provider: libcrux crypto (X-Wing capable) + an in-memory key/value store that we
//! snapshot to `openmls.json` ourselves (SPEC §9).

use std::collections::HashMap;

use openmls_libcrux_crypto::CryptoProvider;
use openmls_memory_storage::MemoryStorage;
use openmls_traits::OpenMlsProvider;
use rainshadow_proto::b64::B64;
use zeroize::Zeroizing;

use crate::api::{ClientError, Result};

pub struct RProvider {
    crypto: CryptoProvider,
    storage: MemoryStorage,
}

impl RProvider {
    pub fn new() -> Result<Self> {
        Ok(Self {
            crypto: CryptoProvider::new().map_err(|e| ClientError::Mls(format!("{e:?}")))?,
            storage: MemoryStorage::default(),
        })
    }

    /// Load a snapshot made by [`RProvider::snapshot`]; `None` (no file yet) = empty store.
    pub fn load(snapshot: Option<&[u8]>) -> Result<Self> {
        let p = Self::new()?;
        if let Some(bytes) = snapshot {
            let pairs: Vec<(B64, B64)> = serde_json::from_slice(bytes)
                .map_err(|e| ClientError::Storage(format!("openmls.json: {e}")))?;
            let mut map = p.storage.values.write().unwrap();
            for (k, v) in pairs {
                map.insert(k.0, v.0);
            }
        }
        Ok(p)
    }

    /// The whole store serialized in memory (never via a plaintext temp file), for
    /// `Paths::write`, which encrypts it when the data dir is encrypted.
    pub fn snapshot(&self) -> Result<Zeroizing<Vec<u8>>> {
        let pairs: Vec<(B64, B64)> = {
            let map: std::sync::RwLockReadGuard<'_, HashMap<Vec<u8>, Vec<u8>>> =
                self.storage.values.read().unwrap();
            map.iter()
                .map(|(k, v)| (B64(k.clone()), B64(v.clone())))
                .collect()
        };
        let out = serde_json::to_vec(&pairs).map_err(|e| ClientError::Storage(e.to_string()));
        for (k, v) in pairs {
            drop(Zeroizing::new(k.0));
            drop(Zeroizing::new(v.0));
        }
        out.map(Zeroizing::new)
    }
}

impl OpenMlsProvider for RProvider {
    type CryptoProvider = CryptoProvider;
    type RandProvider = CryptoProvider;
    type StorageProvider = MemoryStorage;

    fn storage(&self) -> &Self::StorageProvider {
        &self.storage
    }
    fn crypto(&self) -> &Self::CryptoProvider {
        &self.crypto
    }
    fn rand(&self) -> &Self::RandProvider {
        &self.crypto
    }
}
