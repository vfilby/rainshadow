//! The app's one core client and its lifecycle: needs setup → running ⇄ locked.
//!
//! The iOS app always encrypts its data dir (SPEC §9.1): a new install sets a passcode
//! before anything is written ([`rainshadow_core::atrest::create_encrypted`]), and the core
//! only runs between an unlock and the next [`State::lock`] (the app locks whenever it
//! leaves the foreground). Locking shuts the client down, which drops the data key.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use rainshadow_core::atrest::{self, AtRest, DataKey, KdfParams};
use rainshadow_core::{Client, ClientConfig};
use rainshadow_dto::{ErrorDto, EventDto};
use serde::Serialize;
use tokio::sync::RwLock;
use tokio::sync::broadcast::error::RecvError;
use zeroize::Zeroizing;

use crate::keychain;

pub type R<T> = Result<T, ErrorDto>;

/// Delivers one serialized event to Swift.
pub type EventSink = std::sync::Arc<dyn Fn(&[u8]) + Send + Sync>;

pub struct State {
    pub data_dir: PathBuf,
    poll_ms: Mutex<u64>,
    client: RwLock<Option<Client>>,
    startup_error: Mutex<Option<String>>,
    events: EventSink,
    /// Argon2id cost for new passcodes (tests lower it).
    pub kdf: KdfParams,
}

/// What the app shows first, and what Settings → Security can offer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AppInfo {
    pub version: String,
    /// `setup` (no data yet: choose a passcode), `locked` (unlock first), `running`, or
    /// `error` (`startup_error` says why).
    pub phase: &'static str,
    pub startup_error: Option<String>,
    /// The vault has a biometric wrapping (offer Face ID on the lock screen).
    pub biometric_unlock: bool,
    /// Biometric unlock can be set up in this build on this device.
    pub biometric_available: bool,
    pub biometric_unavailable_reason: Option<String>,
    pub min_passcode_len: u32,
}

impl State {
    pub fn new(data_dir: PathBuf, poll_ms: u64, events: EventSink) -> Self {
        State {
            data_dir,
            poll_ms: Mutex::new(poll_ms.max(250)),
            client: RwLock::new(None),
            startup_error: Mutex::new(None),
            events,
            kdf: KdfParams::DEFAULT,
        }
    }

    pub async fn client(&self) -> R<Client> {
        if let Some(c) = self.client.read().await.as_ref() {
            return Ok(c.clone());
        }
        Err(ErrorDto { kind: "locked".into(), message: "rainshadow is locked".into() })
    }

    fn inspect(&self) -> R<AtRest> {
        Ok(atrest::inspect(&self.data_dir)?)
    }

    /// A dir that has never been set up: no vault and no state.
    fn is_fresh(&self) -> bool {
        !self.data_dir.join(atrest::VAULT_FILE).exists()
            && !atrest::PRIVATE_FILES.iter().any(|f| self.data_dir.join(f).exists())
    }

    pub async fn app_info(&self) -> AppInfo {
        let running = self.client.read().await.is_some();
        let avail = keychain::availability();
        let at_rest = if running { None } else { self.inspect().ok() };
        let startup_error = self.startup_error.lock().expect("startup lock").clone();
        let phase = if running {
            "running"
        } else if startup_error.is_some() {
            "error"
        } else {
            match &at_rest {
                Some(AtRest::Encrypted { .. }) => "locked",
                // A plaintext dir with state (not made by this app) is set up like a new one:
                // `setup` encrypts it.
                Some(AtRest::Plaintext) => "setup",
                None => "error",
            }
        };
        let biometric_unlock = match &at_rest {
            Some(AtRest::Encrypted { keychain }) => keychain.is_some(),
            _ if running => self.biometric_enrolled().await,
            _ => false,
        };
        AppInfo {
            version: env!("CARGO_PKG_VERSION").into(),
            phase,
            startup_error,
            biometric_unlock: biometric_unlock && avail.is_ok(),
            biometric_available: avail.is_ok(),
            biometric_unavailable_reason: avail.err(),
            min_passcode_len: atrest::MIN_PASSCODE_LEN as u32,
        }
    }

    async fn biometric_enrolled(&self) -> bool {
        match self.client().await {
            Ok(c) => matches!(c.encryption_status().await, Ok(AtRest::Encrypted { keychain: Some(_) })),
            Err(_) => false,
        }
    }

    /// First run: create the encrypted data dir with `passcode` and start. A plaintext dir
    /// that already has state is opened and encrypted in place instead.
    pub async fn setup(&self, passcode: Zeroizing<String>) -> R<()> {
        if self.client.read().await.is_some() {
            return Err(ErrorDto::invalid("rainshadow is already set up"));
        }
        if self.inspect()?.is_encrypted() {
            return Err(ErrorDto::invalid("rainshadow is already set up; unlock it"));
        }
        atrest::check_new_passcode(&passcode)?;
        if self.is_fresh() {
            let (dir, kdf) = (self.data_dir.clone(), self.kdf);
            let key = blocking(move || Ok(atrest::create_encrypted(&dir, &passcode, kdf)?)).await?;
            self.start(Some(key)).await
        } else {
            self.start(None).await?;
            let c = self.client().await?;
            if let Err(e) = c.enable_encryption(&passcode).await {
                self.lock().await;
                return Err(e.into());
            }
            Ok(())
        }
    }

    pub async fn unlock(&self, passcode: Zeroizing<String>) -> R<()> {
        if self.client.read().await.is_some() {
            return Ok(());
        }
        let dir = self.data_dir.clone();
        let key = blocking(move || Ok(atrest::unlock(&dir, &passcode)?)).await?;
        self.start(Some(key)).await
    }

    /// Shows the system Face ID prompt (blocking thread), then starts.
    pub async fn unlock_biometric(&self) -> R<()> {
        if self.client.read().await.is_some() {
            return Ok(());
        }
        let AtRest::Encrypted { keychain: Some(account) } = self.inspect()? else {
            return Err(ErrorDto::invalid("Face ID unlock isn't set up; use the passcode"));
        };
        let dir = self.data_dir.clone();
        let key = blocking(move || {
            let gone = || ErrorDto {
                kind: "biometric".into(),
                message: "Face ID unlock no longer works (enrolment changed?); use the passcode".into(),
            };
            let kek = keychain::load(&account)
                .map_err(|m| ErrorDto { kind: "biometric".into(), message: m })?
                .ok_or_else(gone)?;
            atrest::unlock_with_keychain_key(&dir, &kek)?.ok_or_else(gone)
        })
        .await?;
        self.start(Some(key)).await
    }

    async fn start(&self, key: Option<DataKey>) -> R<()> {
        let mut slot = self.client.write().await;
        if slot.is_some() {
            return Ok(());
        }
        let mut cfg = ClientConfig::new(self.data_dir.clone());
        cfg.poll_interval = Duration::from_millis(*self.poll_ms.lock().expect("poll lock"));
        cfg.data_key = key;
        cfg.kdf_params = self.kdf;
        match Client::open(cfg).await {
            Ok(client) => {
                self.forward_events(&client);
                client.start();
                *slot = Some(client);
                *self.startup_error.lock().expect("startup lock") = None;
                Ok(())
            }
            Err(e) => {
                let e = ErrorDto::from(e);
                // A wrong key can't get here (the vault checked it); anything else is worth
                // showing on the error screen with Retry.
                *self.startup_error.lock().expect("startup lock") = Some(e.message.clone());
                Err(e)
            }
        }
    }

    fn forward_events(&self, client: &Client) {
        let mut rx = client.subscribe();
        let sink = self.events.clone();
        tokio::spawn(async move {
            loop {
                let ev = match rx.recv().await {
                    Ok(ev) => EventDto::from(&ev),
                    Err(RecvError::Lagged(_)) => EventDto::Resync,
                    Err(RecvError::Closed) => break,
                };
                if let Ok(json) = serde_json::to_vec(&ev) {
                    sink(&json);
                }
            }
        });
    }

    /// Shut the client down and forget the data key. The next call needs an unlock.
    pub async fn lock(&self) {
        let c = self.client.write().await.take();
        let Some(c) = c else { return };
        let _ = c.shutdown().await;
        drop(c);
        // The poller may still hold the engine for a moment (it upgrades a weak reference
        // per pass). Return only once the engine, and with it the data key, is gone: then
        // the data-dir lock is free again.
        let dir = self.data_dir.clone();
        for _ in 0..100 {
            let d = dir.clone();
            let free = tokio::task::spawn_blocking(move || {
                !matches!(atrest::inspect(&d), Err(rainshadow_core::ClientError::Locked(_)))
            })
            .await
            .unwrap_or(true);
            if free {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub async fn retry(&self) {
        *self.startup_error.lock().expect("startup lock") = None;
    }

    pub async fn set_poll_ms(&self, ms: u64) -> R<u64> {
        let ms = ms.clamp(250, 60_000);
        *self.poll_ms.lock().expect("poll lock") = ms;
        if let Ok(c) = self.client().await {
            c.set_poll_interval(Duration::from_millis(ms));
        }
        Ok(ms)
    }

    pub async fn change_passcode(&self, old: Zeroizing<String>, new: Zeroizing<String>) -> R<()> {
        Ok(self.client().await?.change_passcode(&old, &new).await?)
    }

    pub async fn set_biometric(&self, enabled: bool) -> R<()> {
        let client = self.client().await?;
        let old = if enabled {
            keychain::availability().map_err(|m| ErrorDto { kind: "biometric".into(), message: m })?;
            client.add_keychain_unlock(keychain::store).await?
        } else {
            client.remove_keychain_unlock().await?
        };
        if let Some(account) = old {
            keychain::delete(&account);
        }
        Ok(())
    }

    /// Erase everything: stop, delete the Keychain item and the data dir. Needs the
    /// passcode, so a phone left unlocked can't be wiped (or used to wipe) by a passer-by
    /// who only got past Face ID. Back to `setup` afterwards.
    pub async fn erase_all(&self, passcode: Zeroizing<String>) -> R<()> {
        // The running client holds the data-dir lock, so ask it; otherwise look at the dir.
        let at_rest = match self.client().await {
            Ok(c) => c.encryption_status().await?,
            Err(_) => self.inspect()?,
        };
        if let AtRest::Encrypted { keychain } = at_rest {
            // Reads only the vault, so it works while the client runs.
            let dir = self.data_dir.clone();
            blocking(move || Ok(atrest::unlock(&dir, &passcode)?)).await?;
            if let Some(a) = keychain {
                keychain::delete(&a);
            }
        }
        self.lock().await;
        match std::fs::remove_dir_all(&self.data_dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(ErrorDto { kind: "io".into(), message: format!("erasing data: {e}") }),
        }
        *self.startup_error.lock().expect("startup lock") = None;
        Ok(())
    }
}

/// Run slow, blocking work (Argon2id, the Face ID prompt) off the async workers.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> R<T> + Send + 'static) -> R<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ErrorDto::invalid(e.to_string()))?
}
