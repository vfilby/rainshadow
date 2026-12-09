//! OpenMLS provider: libcrux crypto (X-Wing capable) + an in-memory key/value store that we
//! snapshot to `openmls.json` ourselves (SPEC §9).

use std::collections::HashMap;
use std::path::Path;

use openmls_libcrux_crypto::CryptoProvider;
use openmls_memory_storage::MemoryStorage;
use openmls_traits::OpenMlsProvider;
use rainshadow_proto::b64::B64;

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

    /// Load a snapshot written by [`RProvider::save`]; missing file = empty store.
    pub fn load(path: &Path) -> Result<Self> {
        let p = Self::new()?;
        match std::fs::read(path) {
            Ok(bytes) => {
                let pairs: Vec<(B64, B64)> = serde_json::from_slice(&bytes)
                    .map_err(|e| ClientError::Storage(format!("openmls.json: {e}")))?;
                let mut map = p.storage.values.write().unwrap();
                for (k, v) in pairs {
                    map.insert(k.0, v.0);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(ClientError::Storage(e.to_string())),
        }
        Ok(p)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let pairs: Vec<(B64, B64)> = {
            let map: std::sync::RwLockReadGuard<'_, HashMap<Vec<u8>, Vec<u8>>> =
                self.storage.values.read().unwrap();
            map.iter()
                .map(|(k, v)| (B64(k.clone()), B64(v.clone())))
                .collect()
        };
        let bytes =
            serde_json::to_vec(&pairs).map_err(|e| ClientError::Storage(e.to_string()))?;
        crate::store::write_atomic(path, &bytes)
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
