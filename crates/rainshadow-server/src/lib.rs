//! rainshadow-server: the dead-drop relay (SPEC.md §6).
//!
//! The server stores opaque sealed blobs under random-looking 32-byte IDs in three
//! namespaces: append-only mailboxes, overwritable slots and claim-once key-package stores.
//! It has no accounts, sessions or per-client state, and by default it doesn't log IDs.
//!
//! [`router`] builds the axum app so integration tests can run the server in-process.

pub mod db;
mod http;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub use db::Db;
pub use http::router;

/// Source of "now" in whole seconds. Injected so tests can move time forward for TTL.
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> u64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
}

/// A clock that only moves when told to.
#[derive(Default)]
pub struct ManualClock(AtomicU64);

impl ManualClock {
    pub fn new(start: u64) -> Self {
        Self(AtomicU64::new(start))
    }
    pub fn advance(&self, secs: u64) {
        self.0.fetch_add(secs, Ordering::SeqCst);
    }
    pub fn set(&self, secs: u64) {
        self.0.store(secs, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

impl Clock for Arc<ManualClock> {
    fn now(&self) -> u64 {
        self.as_ref().now()
    }
}

/// Default retention: 14 days (SPEC §6.4).
pub const DEFAULT_TTL_SECS: u64 = 14 * 24 * 60 * 60;
/// How often the background sweeper runs.
pub const SWEEP_INTERVAL: Duration = Duration::from_secs(60);

pub struct ServerConfig {
    /// Required on every POST/PUT as `Authorization: Bearer <token>` (SPEC §6.3 POC stub).
    pub write_token: String,
    pub ttl_secs: u64,
    /// Allow mailbox IDs in debug-level logs. Off by default (SPEC §6.5).
    pub debug_log_ids: bool,
}

/// Shared server state; cheap to clone.
#[derive(Clone)]
pub struct AppState {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) db: Db,
    pub(crate) cfg: ServerConfig,
    pub(crate) clock: Box<dyn Clock>,
}

impl AppState {
    pub fn new(db: Db, cfg: ServerConfig, clock: impl Clock) -> Self {
        Self {
            inner: Arc::new(Inner {
                db,
                cfg,
                clock: Box::new(clock),
            }),
        }
    }

    pub fn db(&self) -> &Db {
        &self.inner.db
    }

    pub fn now(&self) -> u64 {
        self.inner.clock.now()
    }

    pub fn ttl_secs(&self) -> u64 {
        self.inner.cfg.ttl_secs
    }

    /// Runs one expiry pass now.
    pub fn sweep(&self) -> rusqlite::Result<db::SweepStats> {
        self.inner.db.sweep(self.now(), self.ttl_secs())
    }
}

/// Runs [`AppState::sweep`] every `every` until the task is dropped or aborted.
pub fn spawn_sweeper(state: AppState, every: Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let s = state.clone();
            match tokio::task::spawn_blocking(move || s.sweep()).await {
                Ok(Ok(stats)) => tracing::debug!(?stats, "sweep"),
                Ok(Err(e)) => tracing::warn!("sweep failed: {e}"),
                Err(e) => tracing::warn!("sweep task failed: {e}"),
            }
        }
    })
}

/// Meta key the generated write token is persisted under.
pub const META_WRITE_TOKEN: &str = "write_token";

/// Generates a fresh random write token (32 bytes, base64url).
pub fn generate_token() -> String {
    use rand::RngCore;
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    rainshadow_proto::b64::encode(&b)
}
