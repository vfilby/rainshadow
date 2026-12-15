//! The app's one core client and its lifecycle: needs setup → running ⇄ locked.
//!
//! The iOS app always encrypts its data dir (SPEC §9.1): a new install sets a passcode
//! before anything is written ([`rainshadow_core::atrest::create_encrypted`]), and the core
//! only runs between an unlock and the next [`State::lock`] (the app locks whenever it
//! leaves the foreground). Locking shuts the client down, which drops the data key.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rainshadow_core::atrest::{self, AtRest, DataKey, KdfParams};
use rainshadow_core::{Client, ClientConfig};
use rainshadow_dto::{ErrorDto, EventDto};
use serde::Serialize;
use tokio::sync::RwLock;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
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
    /// Bumped by every `lock`. An unlock that started before a lock can't start the core
    /// after it (the app went to the background while Argon2id was running).
    lock_gen: AtomicU64,
    /// Cancelled by `lock`, then replaced. Every call that may hold a `Client` (and with
    /// it the engine and the data key) takes the current token *before* it starts
    /// (`cancel_token`) and runs under it (`guarded`), so a call that got its `Client` just
    /// as the app locked is dropped by the lock too, however late it got going.
    cancel: Mutex<CancellationToken>,
    /// Wrong passcodes in a row, and when the last one was: after three, each try waits
    /// longer (on top of Argon2id's cost).
    failures: Mutex<(u32, Option<Instant>)>,
    /// Relays this device posts wakes to (SPEC §8.9), from the app's build settings.
    /// Settable while locked; used at the next start.
    push_relays: Mutex<Vec<String>>,
    /// Test hook: `unlock` reports here once its key is derived, then waits for the go
    /// (so a test can lock at exactly that point).
    #[cfg(test)]
    pub unlock_pause: Mutex<Option<(tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>)>>,
}

/// What the app shows first, and what Settings → Security can offer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AppInfo {
    pub version: String,
    /// `setup` (no data yet: choose a passcode, or decline one), `locked` (unlock first;
    /// with `encrypted` false, `open_plain` does it without a passcode), `running`, or
    /// `error` (`startup_error` says why).
    pub phase: &'static str,
    pub startup_error: Option<String>,
    /// The data dir is encrypted: a passcode (or biometrics) unlocks it, and Settings can
    /// change or remove the passcode. False once the user declined one (SPEC §9.1): the
    /// files are plaintext, `open_plain` opens them, and `add_passcode` encrypts them later.
    pub encrypted: bool,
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
            lock_gen: AtomicU64::new(0),
            cancel: Mutex::new(CancellationToken::new()),
            failures: Mutex::new((0, None)),
            push_relays: Mutex::new(Vec::new()),
            #[cfg(test)]
            unlock_pause: Mutex::new(None),
        }
    }

    /// Where this device remembers that the data dir is encrypted and how far its rollback
    /// counter got (SPEC §9.1, #28): the Keychain on iOS; on Android a file beside the data
    /// dir in the app's no-backup storage; nothing in host tests.
    fn at_rest_anchor(&self) -> Option<std::sync::Arc<dyn rainshadow_core::atrest::AtRestAnchor>> {
        #[cfg(target_os = "ios")]
        return Some(std::sync::Arc::new(crate::keychain::Anchor));
        #[cfg(target_os = "android")]
        return self.data_dir.parent().map(|p| {
            let a: std::sync::Arc<dyn rainshadow_core::atrest::AtRestAnchor> =
                std::sync::Arc::new(atrest::FileAnchor::new(p.join("rainshadow-at-rest")));
            a
        });
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        None
    }

    pub fn set_push_relays(&self, relays: Vec<String>) {
        *self.push_relays.lock().expect("relays lock") = relays;
    }

    /// The token the next call runs under. Take it before anything that could clone the
    /// `Client`: a `lock` that happens afterwards cancels this very token.
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.lock().expect("cancel lock").clone()
    }

    /// Run `call` until it finishes or `token` is cancelled by a `lock`, whichever is first;
    /// a cancelled call is dropped where it stands and answers `locked`. (A send that was
    /// half done is in the persistent outbox and goes out after the next unlock.)
    pub async fn guarded<T>(
        &self,
        token: CancellationToken,
        call: impl std::future::Future<Output = R<T>>,
    ) -> R<T> {
        tokio::select! {
            biased;
            _ = token.cancelled() => Err(ErrorDto { kind: "locked".into(), message: "rainshadow was locked meanwhile".into() }),
            r = call => r,
        }
    }

    fn generation(&self) -> u64 {
        self.lock_gen.load(Ordering::SeqCst)
    }

    /// Refuse a passcode try while backing off after repeated wrong ones.
    fn check_backoff(&self) -> R<()> {
        let (n, last) = *self.failures.lock().expect("failures lock");
        if n < 3 {
            return Ok(());
        }
        let wait = Duration::from_secs((1u64 << (n - 3).min(6)).min(60));
        let since = last.map(|t| t.elapsed()).unwrap_or(wait);
        if since < wait {
            let left = (wait - since).as_secs() + 1;
            return Err(ErrorDto {
                kind: "wait".into(),
                message: format!("Too many wrong passcodes. Try again in {left} s."),
            });
        }
        Ok(())
    }

    fn record_passcode<T>(&self, r: &R<T>) {
        let mut f = self.failures.lock().expect("failures lock");
        match r {
            Ok(_) => *f = (0, None),
            Err(e) if e.kind == "wrong_passcode" => *f = (f.0.saturating_add(1), Some(Instant::now())),
            Err(_) => {}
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
        let inspected = if running { None } else { Some(self.inspect()) };
        // A data dir that can't be read is an error worth showing, not a blank screen.
        let unreadable = match &inspected {
            Some(Err(e)) => Some(e.message.clone()),
            _ => None,
        };
        let at_rest = inspected.and_then(Result::ok);
        let startup_error = self.startup_error.lock().expect("startup lock").clone().or(unreadable);
        let phase = if running {
            "running"
        } else if startup_error.is_some() {
            "error"
        } else {
            match &at_rest {
                Some(AtRest::Encrypted { .. }) => "locked",
                // Plaintext with state: the user declined a passcode, and `open_plain`
                // opens it. Empty: a first run.
                Some(AtRest::Plaintext) if !self.is_fresh() => "locked",
                Some(AtRest::Plaintext) => "setup",
                None => "error",
            }
        };
        let (encrypted, biometric_unlock) = match &at_rest {
            Some(AtRest::Encrypted { keychain }) => (true, keychain.is_some()),
            _ if running => match self.running_at_rest().await {
                Some(AtRest::Encrypted { keychain }) => (true, keychain.is_some()),
                _ => (false, false),
            },
            _ => (false, false),
        };
        AppInfo {
            version: rainshadow_version::LONG.into(),
            phase,
            startup_error,
            encrypted,
            biometric_unlock: biometric_unlock && avail.is_ok(),
            biometric_available: avail.is_ok(),
            biometric_unavailable_reason: avail.err(),
            min_passcode_len: atrest::MIN_PASSCODE_LEN as u32,
        }
    }

    /// What the running client says about the dir (it holds the lock, so `inspect` can't).
    async fn running_at_rest(&self) -> Option<AtRest> {
        match self.client().await {
            Ok(c) => c.encryption_status().await.ok(),
            Err(_) => None,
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
        let generation = self.generation();
        if self.is_fresh() {
            let (dir, kdf) = (self.data_dir.clone(), self.kdf);
            let key = blocking(move || Ok(atrest::create_encrypted(&dir, &passcode, kdf)?)).await?;
            self.start(Some(key), generation).await
        } else {
            self.start(None, generation).await?;
            let c = self.client().await?;
            if let Err(e) = c.enable_encryption(&passcode).await {
                drop(c);
                self.lock().await;
                return Err(e.into());
            }
            Ok(())
        }
    }

    /// No passcode (SPEC §9.1, the setup screen's "Continue without a passcode"): a fresh
    /// dir is created with plaintext files, and a plaintext dir with state is opened again
    /// (after `lock`, or in a fresh process). An encrypted dir is refused: `unlock` it.
    pub async fn open_plain(&self) -> R<()> {
        if self.client.read().await.is_some() {
            return Ok(());
        }
        if self.inspect()?.is_encrypted() {
            return Err(ErrorDto::invalid("rainshadow has a passcode here; unlock it with that"));
        }
        let generation = self.generation();
        self.start(None, generation).await
    }

    pub async fn unlock(&self, passcode: Zeroizing<String>) -> R<()> {
        if self.client.read().await.is_some() {
            return Ok(());
        }
        self.check_backoff()?;
        let generation = self.generation();
        let dir = self.data_dir.clone();
        let key = blocking(move || Ok(atrest::unlock(&dir, &passcode)?)).await;
        self.record_passcode(&key);
        #[cfg(test)]
        {
            let pause = self.unlock_pause.lock().expect("pause lock").take();
            if let Some((reached, go)) = pause {
                let _ = reached.send(());
                let _ = go.await;
            }
        }
        self.start(Some(key?), generation).await
    }

    /// Shows the system Face ID prompt (blocking thread), then starts. On Android the app
    /// has already shown its biometric prompt and passes the wrapping key it unsealed.
    pub async fn unlock_biometric(&self, kek: Option<Zeroizing<[u8; 32]>>) -> R<()> {
        if self.client.read().await.is_some() {
            return Ok(());
        }
        let AtRest::Encrypted { keychain: Some(account) } = self.inspect()? else {
            return Err(ErrorDto::invalid("Face ID unlock isn't set up; use the passcode"));
        };
        let generation = self.generation();
        let dir = self.data_dir.clone();
        let key = blocking(move || {
            let gone = || ErrorDto {
                kind: "biometric".into(),
                message: "Face ID unlock no longer works (enrolment changed?); use the passcode".into(),
            };
            let kek = match kek {
                Some(k) => k,
                None => keychain::load(&account)
                    .map_err(|m| ErrorDto { kind: "biometric".into(), message: m })?
                    .ok_or_else(gone)?,
            };
            atrest::unlock_with_keychain_key(&dir, &kek)?.ok_or_else(gone)
        })
        .await?;
        self.start(Some(key), generation).await
    }

    /// Open the core with `key`, unless a `lock` happened since `generation` was read (the
    /// key is dropped unused then).
    async fn start(&self, key: Option<DataKey>, generation: u64) -> R<()> {
        let mut slot = self.client.write().await;
        if self.generation() != generation {
            return Err(ErrorDto { kind: "locked".into(), message: "rainshadow was locked meanwhile".into() });
        }
        if slot.is_some() {
            return Ok(());
        }
        let mut cfg = ClientConfig::new(self.data_dir.clone());
        cfg.poll_interval = Duration::from_millis(*self.poll_ms.lock().expect("poll lock"));
        cfg.data_key = key;
        cfg.kdf_params = self.kdf;
        cfg.push_relays.extend(self.push_relays.lock().expect("relays lock").iter().cloned());
        cfg.at_rest_anchor = self.at_rest_anchor();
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
    /// Returns once the engine (and with it the data key) is gone: `true`, or `false` if
    /// something still holds it after the wait.
    pub async fn lock(&self) -> bool {
        self.lock_gen.fetch_add(1, Ordering::SeqCst);
        let c = self.client.write().await.take();
        // Once the slot is empty, swap the token: a call that took the old one may hold a
        // `Client` and is cancelled below; one that takes the new token finds no `Client`.
        let running = std::mem::replace(
            &mut *self.cancel.lock().expect("cancel lock"),
            CancellationToken::new(),
        );
        if let Some(c) = c {
            let _ = c.shutdown().await;
        }
        // The poller lets go within a pass. Calls in flight hold their own `Client`: give
        // them a moment (a send that's half done is in the persistent outbox and goes out
        // after the next unlock), then cancel them.
        if self.engine_gone(20).await {
            running.cancel();
            return true;
        }
        running.cancel();
        self.engine_gone(400).await
    }

    /// Poll the data-dir lock every 50 ms, up to `tries` times.
    async fn engine_gone(&self, tries: u32) -> bool {
        for _ in 0..tries {
            let d = self.data_dir.clone();
            let free = tokio::task::spawn_blocking(move || {
                !matches!(atrest::inspect(&d), Err(rainshadow_core::ClientError::Locked(_)))
            })
            .await
            .unwrap_or(false);
            if free {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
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

    /// Encrypt a plaintext data dir under `passcode` while it runs (Settings → "Set a
    /// passcode"). Refused when it already has one.
    pub async fn add_passcode(&self, passcode: Zeroizing<String>) -> R<()> {
        Ok(self.client().await?.enable_encryption(&passcode).await?)
    }

    /// Back to plaintext files (Settings → "Remove passcode"). Needs the passcode, with the
    /// unlock backoff, so a phone left unlocked can't be stripped of it by a passer-by. The
    /// biometric wrapping goes with it; on Android the app forgets its sealed key on the
    /// answer.
    pub async fn remove_passcode(&self, passcode: Zeroizing<String>) -> R<()> {
        let client = self.client().await?;
        self.check_backoff()?;
        let r = client.disable_encryption(&passcode).await.map_err(ErrorDto::from);
        self.record_passcode(&r);
        if let Some(account) = r? {
            keychain::delete(&account);
        }
        Ok(())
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

    /// Android: turn biometric unlock on and hand the new wrapping key to the app, which
    /// seals it in the Android Keystore (behind a biometric prompt it has already passed).
    /// Returns `(account, key)`; if the app can't keep it, it turns biometric unlock off
    /// again with `set_biometric` false.
    pub async fn enable_biometric_key(&self) -> R<(String, Zeroizing<[u8; 32]>)> {
        keychain::availability().map_err(|m| ErrorDto { kind: "biometric".into(), message: m })?;
        let client = self.client().await?;
        let mut out: Option<(String, Zeroizing<[u8; 32]>)> = None;
        client
            .add_keychain_unlock(|account, kek| {
                out = Some((account.to_owned(), Zeroizing::new(*kek)));
                Ok(())
            })
            .await?;
        out.ok_or_else(|| ErrorDto::invalid("no wrapping key was made"))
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
            self.check_backoff()?;
            // Reads only the vault, so it works while the client runs.
            let dir = self.data_dir.clone();
            let r = blocking(move || Ok(atrest::unlock(&dir, &passcode)?)).await;
            self.record_passcode(&r);
            r?;
            if let Some(a) = keychain {
                keychain::delete(&a);
            }
        }
        if !self.lock().await {
            // A live engine could write files back into the erased dir.
            return Err(ErrorDto { kind: "busy".into(), message: "rainshadow is still busy; try again in a moment".into() });
        }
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
