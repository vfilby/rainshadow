//! SQLite storage (SPEC §6.1): the three opaque namespaces (append logs, single-value slots,
//! key-package stores), keyed by 32-byte stored IDs (outer IDs for network objects, raw IDs
//! for invite mailboxes), plus what admission and auth need: ticket hashes, network IDs with
//! the day they were last written to, network key hashes and invite key hashes. Nothing
//! links a stored object to a network.
//!
//! Times are whole seconds from the injected [`crate::Clock`]. An object is alive while
//! `now < written + ttl`, i.e. `written > now - ttl`. Reads filter on that, so expiry is
//! exact even between sweeps.

use std::sync::Mutex;

use rainshadow_proto::api::{
    KEY_GRACE_SECS, KP_CLAIMS_PER_HOUR, MAX_ENTRIES_PER_MAILBOX, MAX_FETCH_BYTES, MAX_INVITE_ENTRIES, MAX_JOINS_PER_MAILBOX,
    REKEY_WINDOW_SECS,
};
use rainshadow_proto::hook::{HOOK_SUBMITS_PER_MINUTE, MAX_HOOK_ENTRIES_PER_MAILBOX, PointerVerdict};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

/// Schema migrations, in order; `PRAGMA user_version` counts how many have run. Released
/// entries are never edited or reordered: a schema change is a new entry at the end.
///
/// The first is the schema as it stood before versioning, written idempotently so it also
/// adopts databases from those servers (their `user_version` is 0).
const MIGRATIONS: &[&str] = &[SCHEMA_1, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5];

/// The schema version this server writes.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

const SCHEMA_1: &str = "
CREATE TABLE IF NOT EXISTS meta (
    k TEXT PRIMARY KEY,
    v TEXT NOT NULL
);
-- Per-mailbox seq counter. Kept after the entries expire so cursors never go backwards
-- (SPEC §6.4); dropped once the mailbox has had no live entries for a further ttl.
CREATE TABLE IF NOT EXISTS mailboxes (
    id          BLOB PRIMARY KEY,
    last_seq    INTEGER NOT NULL,
    last_append INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS entries (
    mailbox   BLOB NOT NULL,
    seq       INTEGER NOT NULL,
    payload   BLOB NOT NULL,
    is_commit INTEGER NOT NULL,
    created   INTEGER NOT NULL,
    PRIMARY KEY (mailbox, seq)
) WITHOUT ROWID;
-- v0 allowed one commit per mailbox; v1 keeps up to MAX_COMMITS_PER_MAILBOX and clients
-- apply the first *valid* one (SPEC §6.2), so the unique index is gone.
DROP INDEX IF EXISTS entries_one_commit;
CREATE INDEX IF NOT EXISTS entries_commits ON entries (mailbox, seq) WHERE is_commit = 1;
CREATE INDEX IF NOT EXISTS entries_created ON entries (created);
CREATE TABLE IF NOT EXISTS slots (
    id      BLOB PRIMARY KEY,
    payload BLOB NOT NULL,
    updated INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS kps (
    n       INTEGER PRIMARY KEY AUTOINCREMENT,
    store   BLOB NOT NULL,
    payload BLOB NOT NULL,
    created INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS kps_store ON kps (store, n);
CREATE INDEX IF NOT EXISTS kps_created ON kps (created);
-- v2 API (SPEC §6.1, §6.3). The v1 server-wide write token is gone.
DELETE FROM meta WHERE k = 'write_token';
CREATE TABLE IF NOT EXISTS tickets (
    hash    BLOB PRIMARY KEY,
    created INTEGER NOT NULL
) WITHOUT ROWID;
-- last_day: UTC day number of the last write, no finer.
CREATE TABLE IF NOT EXISTS networks (
    id       BLOB PRIMARY KEY,
    last_day INTEGER NOT NULL
) WITHOUT ROWID;
-- expires: NULL while the key has no successor; else when it stops writing. It may register
-- successors until expires + REKEY_WINDOW_SECS.
CREATE TABLE IF NOT EXISTS net_keys (
    network BLOB NOT NULL,
    hash    BLOB NOT NULL,
    expires INTEGER,
    PRIMARY KEY (network, hash)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS invites (
    mailbox BLOB PRIMARY KEY,
    hash    BLOB NOT NULL,
    expires INTEGER NOT NULL
) WITHOUT ROWID;
";

/// Which write path created a mailbox (SPEC §6.1): a network's scope or an invite key. The
/// two live in one ID namespace, so without this an invite key registered for the outer ID
/// of another network's epoch mailbox could append to it. NULL for mailboxes from before
/// this column: either path may append to those until they are forgotten.
const SCHEMA_2: &str = "
ALTER TABLE mailboxes ADD COLUMN kind INTEGER;
";

/// Signed epoch mailboxes (SPEC §6.2). `digest` is SHA-256 of a signed entry's payload, so
/// nobody who can read the mailbox can replay its entries; NULL for every other entry.
/// `is_commit` keeps its name but now marks entries signed with the join key (external
/// commits), the only ones the server caps; the commit flag of older entries stays as it
/// was, in mailboxes that no signed append can reach.
const SCHEMA_3: &str = "
ALTER TABLE entries ADD COLUMN digest BLOB;
CREATE INDEX IF NOT EXISTS entries_digest ON entries (mailbox, digest) WHERE digest IS NOT NULL;
";

/// Owner-bound KeyPackage stores (SPEC §6.1, issue #4): per store, the hash of the token
/// claims must show, its last-resort KeyPackage, and how many one-time KeyPackages it
/// handed out in the current hour. A row lives `ttl` after the owner's last deposit or
/// count (`updated`). Stores without a row are from before: they take claims without a
/// token, and nothing deposits into them any more, so they empty out within a ttl.
const SCHEMA_4: &str = "
CREATE TABLE IF NOT EXISTS kp_stores (
    id               BLOB PRIMARY KEY,
    claim_hash       BLOB NOT NULL,
    last_resort      BLOB,
    last_resort_used INTEGER NOT NULL DEFAULT 0,
    claim_hour       INTEGER NOT NULL DEFAULT 0,
    claims           INTEGER NOT NULL DEFAULT 0,
    updated          INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS kp_stores_updated ON kp_stores (updated);
";

/// Webhooks (SPEC §8.12): per hook, the network that made it, the hash of the token sealers
/// present, and its current pointer: the outer ID of the epoch mailbox it delivers to, the
/// hash of the hook public key entries must be sealed to, the member key that set it (it
/// signs a deletion), its counter, and the signed pointer itself as sealers read it. Only
/// the current pointer is kept: a re-point overwrites, and nothing records where the hook
/// delivered before. `wake_seed` is the hook's wake sender key; `wake_regs` the caps of
/// the devices to wake for its entries (postcard; NULL = none). `minute`/`submits` count
/// sealed entries in the current minute; `signed_ms` is the pointer's own signing time.
/// `entries.is_hook` marks hook entries, which have their own live cap per mailbox
/// ([`MAX_HOOK_ENTRIES_PER_MAILBOX`]) so a token holder can't fill the mailbox members
/// commit in.
const SCHEMA_5: &str = "
CREATE TABLE IF NOT EXISTS hooks (
    id          BLOB PRIMARY KEY,
    network     BLOB NOT NULL,
    token_hash  BLOB NOT NULL,
    counter     INTEGER NOT NULL,
    mailbox     BLOB NOT NULL,
    pk_hash     BLOB NOT NULL,
    member_pk   BLOB NOT NULL,
    pointer     BLOB NOT NULL,
    signed_ms   INTEGER NOT NULL DEFAULT 0,
    wake_seed   BLOB NOT NULL,
    wake_regs   BLOB,
    minute      INTEGER NOT NULL DEFAULT 0,
    submits     INTEGER NOT NULL DEFAULT 0,
    created     INTEGER NOT NULL,
    updated     INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS hooks_network ON hooks (network);
ALTER TABLE entries ADD COLUMN is_hook INTEGER NOT NULL DEFAULT 0;
CREATE INDEX IF NOT EXISTS entries_hooks ON entries (mailbox, seq) WHERE is_hook = 1;
";

/// A hook as stored ([`SCHEMA_5`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRow {
    pub network: [u8; 16],
    pub token_hash: [u8; 32],
    pub counter: u64,
    /// Outer ID of the epoch mailbox.
    pub mailbox: [u8; 32],
    pub pk_hash: [u8; 32],
    pub member_pk: [u8; 32],
    /// JSON of the stored `PointerRequest`.
    pub pointer: Vec<u8>,
    pub signed_ms: u64,
    pub wake_seed: [u8; 32],
    pub wake_regs: Option<Vec<u8>>,
}

/// The outcome of a re-point ([`Db::hook_repoint`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookRepoint {
    Ok,
    NotFound,
    /// The counter didn't move forward (or too far), or a refresh that isn't one.
    Stale,
    /// The chain doesn't extend the stored one.
    Fork,
}

/// The outcome of a sealed submission ([`Db::hook_submit`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookSubmit {
    Appended { seq: u64 },
    NotFound,
    BadToken,
    /// Sealed to a key the pointer has moved past.
    StaleKey,
    /// Over [`HOOK_SUBMITS_PER_MINUTE`] this minute.
    RateLimited,
    /// The epoch mailbox holds its cap.
    Full,
}

/// What a KeyPackage store holds, as its owner sees it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct KpStatus {
    /// Live one-time KeyPackages.
    pub count: u64,
    pub last_resort: bool,
    pub last_resort_used: bool,
}

/// The outcome of a claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KpClaim {
    /// A one-time KeyPackage (now removed) or the last resort (kept).
    Found(Vec<u8>),
    Empty,
    /// The store has a claim token and this wasn't it.
    BadToken,
}

/// Which write path an append comes through. A mailbox keeps the kind of its first append.
/// An invite append to a scoped or signed mailbox is refused, and so is an unsigned append
/// to a signed one. A scoped append takes over an invite mailbox and a signed append takes
/// over an invite or scoped one, deleting what is there: the IDs of both are hashes nobody
/// can pick (a signed one of keys only an epoch's members or joiners hold), so an earlier
/// write of another kind under them can only be a squat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailboxKind {
    /// `POST /v2/n/mailbox` with the network key (stored under the outer ID).
    Scoped = 0,
    /// `POST /v2/invite` with the invite key registered for that raw ID.
    Invite = 1,
    /// `POST /v2/n/mailbox` with the network key and an epoch signature: an epoch mailbox.
    Signed = 2,
}

impl MailboxKind {
    /// Live entries a mailbox of this kind holds.
    pub fn max_entries(self) -> u64 {
        match self {
            MailboxKind::Scoped | MailboxKind::Signed => MAX_ENTRIES_PER_MAILBOX,
            MailboxKind::Invite => MAX_INVITE_ENTRIES,
        }
    }

    /// Whether an append of this kind takes over a mailbox of kind `have`, rather than
    /// being refused.
    fn takes_over(self, have: i64) -> bool {
        match self {
            MailboxKind::Invite => false,
            MailboxKind::Scoped => have == MailboxKind::Invite as i64,
            MailboxKind::Signed => true,
        }
    }
}

/// Runs the migrations `conn` hasn't had, each in its own transaction. `path` is the file
/// to back up first (None for in-memory databases).
fn migrate(conn: &Connection, path: Option<&str>) -> anyhow::Result<()> {
    let have: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    anyhow::ensure!(
        have <= SCHEMA_VERSION,
        "the database has schema version {have}, written by a newer rainshadow-server (this \
         one knows up to {SCHEMA_VERSION}); run the newer server, or restore the backup made \
         when it upgraded the database"
    );
    if have == SCHEMA_VERSION {
        return Ok(());
    }
    let has_tables: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table')",
        [],
        |r| r.get(0),
    )?;
    if let (Some(path), true) = (path, has_tables) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let dest = format!("{path}.schema{have}-{now}.bak");
        conn.execute("VACUUM INTO ?1", [&dest])?;
        restrict(&dest)?;
        tracing::info!(from = have, to = SCHEMA_VERSION, backup = %dest, "migrating database");
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(have as usize) {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as u32)?;
        tx.commit()?;
    }
    Ok(())
}

/// Creates `path` readable by its owner only, if it doesn't exist yet. SQLite gives the
/// `-wal` and `-shm` files the database file's permissions.
fn create_private(path: &str) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    match o.open(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// Makes an existing file owner-only.
fn restrict(path: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Unused tickets are dropped after this long.
pub const TICKET_TTL_SECS: u64 = 30 * 24 * 3600;

/// What a presented network key may do (SPEC §6.3, §7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    /// May write. `expires` is set once it has a successor (grace).
    Valid { expires: Option<u64> },
    /// Past its grace but inside the rekey window: may only register a successor.
    Rekey,
    /// Unknown, or for another network, or past the rekey window.
    Invalid,
}

/// Result of [`Db::append`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppendOutcome {
    /// Stored at `seq`, or a signed payload already live in the mailbox, at `seq`.
    Appended { seq: u64 },
    /// A join-signed append, but the mailbox already holds [`MAX_JOINS_PER_MAILBOX`] live
    /// ones; `commit_seq` is the first of them.
    Conflict { commit_seq: u64 },
    /// The mailbox holds [`MAX_ENTRIES_PER_MAILBOX`] live entries.
    Full,
    /// The mailbox was created through the other write path ([`MailboxKind`]).
    WrongKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEntry {
    pub seq: u64,
    pub payload: Vec<u8>,
}

/// Rows removed by one [`Db::sweep`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SweepStats {
    pub entries: usize,
    pub slots: usize,
    pub kps: usize,
    pub mailboxes: usize,
    pub tickets: usize,
    pub networks: usize,
    pub keys: usize,
    pub invites: usize,
    pub hooks: usize,
}

fn day(now: u64) -> i64 {
    (now / 86_400) as i64
}

pub struct Db {
    conn: Mutex<Connection>,
}

fn cutoff(now: u64, ttl: u64) -> i64 {
    now as i64 - ttl as i64
}

fn clamp_i64(v: u64) -> i64 {
    v.min(i64::MAX as u64) as i64
}

impl Db {
    /// Opens (creating if needed) the database at `path`; `":memory:"` for an in-memory one.
    ///
    /// Brings the schema up to [`SCHEMA_VERSION`]. An existing file that needs migrating is
    /// first copied to `<path>.schema<N>-<unix time>.bak`, so an upgrade can always be undone
    /// by putting that file back under the older server. A database written by a newer
    /// server is refused rather than used.
    pub fn open(path: &str) -> anyhow::Result<Self> {
        let conn = if path == ":memory:" {
            Connection::open_in_memory()?
        } else {
            create_private(path)?;
            let c = Connection::open(path)?;
            c.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
            c.pragma_update(None, "synchronous", "NORMAL")?;
            // No temp files: the container image has a read-only root and no writable /tmp.
            c.pragma_update(None, "temp_store", "MEMORY")?;
            c
        };
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&conn, (path != ":memory:").then_some(path))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Writes a consistent copy of the database at `src` to `dest` (which must not exist),
    /// safely while a server is using `src`. The copy is not migrated.
    pub fn backup(src: &str, dest: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            std::path::Path::new(src).exists(),
            "no database at {src}"
        );
        anyhow::ensure!(
            !std::path::Path::new(dest).exists(),
            "{dest} already exists"
        );
        let c = Connection::open_with_flags(src, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute("VACUUM INTO ?1", [dest])?;
        restrict(dest)?;
        Ok(())
    }

    /// The schema version of an open database.
    pub fn schema_version(&self) -> rusqlite::Result<u32> {
        self.conn()
            .pragma_query_value(None, "user_version", |r| r.get(0))
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite itself consistent (transactions roll
        // back on drop), so poisoning is safe to ignore.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn meta_get(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.conn()
            .query_row("SELECT v FROM meta WHERE k = ?1", [key], |r| r.get(0))
            .optional()
    }

    pub fn meta_set(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn().execute(
            "INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT (k) DO UPDATE SET v = excluded.v",
            [key, value],
        )?;
        Ok(())
    }

    /// Appends to a mailbox (SPEC §6.2). In a [`MailboxKind::Signed`] mailbox, entries
    /// signed with the join key (`join`) are capped at [`MAX_JOINS_PER_MAILBOX`] live ones,
    /// and a payload already live there isn't stored twice (its seq is the answer); every
    /// mailbox holds at most [`MailboxKind::max_entries`]. The checks, the seq bump and the
    /// insert happen in one transaction under the connection lock, so concurrent appends
    /// get dense, unique seqs and the order is total.
    pub fn append(
        &self,
        id: &[u8; 32],
        payload: &[u8],
        join: bool,
        kind: MailboxKind,
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<AppendOutcome> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let out = Self::append_in(&tx, id, payload, join, false, kind, now, ttl)?;
        if matches!(out, AppendOutcome::Appended { .. }) {
            tx.commit()?;
        }
        Ok(out)
    }

    /// [`Db::append`] inside a transaction the caller commits (a hook submission appends and
    /// counts in one, [`Db::hook_submit`]). `hook` entries have their own live cap
    /// ([`MAX_HOOK_ENTRIES_PER_MAILBOX`]) within the mailbox's.
    #[allow(clippy::too_many_arguments)]
    fn append_in(
        tx: &Connection,
        id: &[u8; 32],
        payload: &[u8],
        join: bool,
        hook: bool,
        kind: MailboxKind,
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<AppendOutcome> {
        let existing: Option<(i64, Option<i64>)> = tx
            .query_row(
                "SELECT last_seq, kind FROM mailboxes WHERE id = ?1",
                [&id[..]],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((_, Some(k))) = existing
            && k != kind as i64
        {
            if !kind.takes_over(k) {
                return Ok(AppendOutcome::WrongKind);
            }
            // Take back a mailbox that was squatted under another kind (see
            // `MailboxKind`): junk and any invite registration go.
            tx.execute("DELETE FROM entries WHERE mailbox = ?1", [&id[..]])?;
            tx.execute("DELETE FROM invites WHERE mailbox = ?1", [&id[..]])?;
            tx.execute(
                "UPDATE mailboxes SET kind = ?2 WHERE id = ?1",
                params![&id[..], kind as i64],
            )?;
        }
        let signed = kind == MailboxKind::Signed;
        let digest: Option<[u8; 32]> = signed.then(|| Sha256::digest(payload).into());
        if let Some(d) = &digest {
            // A replay (or a retry of a write that went through) is answered, not stored.
            let had: Option<i64> = tx
                .query_row(
                    "SELECT seq FROM entries WHERE mailbox = ?1 AND digest = ?2 AND created > ?3",
                    params![&id[..], &d[..], cutoff(now, ttl)],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(seq) = had {
                return Ok(AppendOutcome::Appended { seq: seq as u64 });
            }
        }
        let live: i64 = tx.query_row(
            "SELECT COUNT(*) FROM entries WHERE mailbox = ?1 AND created > ?2",
            params![&id[..], cutoff(now, ttl)],
            |r| r.get(0),
        )?;
        if live as u64 >= kind.max_entries() {
            return Ok(AppendOutcome::Full);
        }
        if hook {
            let hooks: i64 = tx.query_row(
                "SELECT COUNT(*) FROM entries WHERE mailbox = ?1 AND is_hook = 1 AND created > ?2",
                params![&id[..], cutoff(now, ttl)],
                |r| r.get(0),
            )?;
            if hooks as u64 >= MAX_HOOK_ENTRIES_PER_MAILBOX {
                return Ok(AppendOutcome::Full);
            }
        }
        let join = join && signed;
        if join {
            let (n, first): (i64, Option<i64>) = tx.query_row(
                "SELECT COUNT(*), MIN(seq) FROM entries
                 WHERE mailbox = ?1 AND is_commit = 1 AND created > ?2",
                params![&id[..], cutoff(now, ttl)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if n as u64 >= MAX_JOINS_PER_MAILBOX {
                return Ok(AppendOutcome::Conflict {
                    commit_seq: first.unwrap_or(0) as u64,
                });
            }
        }
        let seq = existing.map(|(last, _)| last).unwrap_or(0) + 1;
        let now = clamp_i64(now);
        // A mailbox from before `kind` existed takes the kind of its next append.
        tx.execute(
            "INSERT INTO mailboxes (id, last_seq, last_append, kind) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET last_seq = excluded.last_seq,
                                            last_append = excluded.last_append,
                                            kind = COALESCE(mailboxes.kind, excluded.kind)",
            params![&id[..], seq, now, kind as i64],
        )?;
        tx.execute(
            "INSERT INTO entries (mailbox, seq, payload, is_commit, created, digest, is_hook)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![&id[..], seq, payload, join, now, digest.as_ref().map(|d| &d[..]), hook],
        )?;
        Ok(AppendOutcome::Appended { seq: seq as u64 })
    }

    // ---------------------------------------------------------------------------------
    // webhooks (SPEC §8.12)
    // ---------------------------------------------------------------------------------

    /// Makes a hook with its first pointer. False if the ID is taken.
    #[allow(clippy::too_many_arguments)]
    pub fn hook_create(
        &self,
        id: &[u8; 16],
        network: &[u8; 16],
        token_hash: &[u8; 32],
        counter: u64,
        mailbox: &[u8; 32],
        pk_hash: &[u8; 32],
        member_pk: &[u8; 32],
        pointer: &[u8],
        signed_ms: u64,
        wake_seed: &[u8; 32],
        now: u64,
    ) -> rusqlite::Result<bool> {
        let n = self.conn().execute(
            "INSERT OR IGNORE INTO hooks (id, network, token_hash, counter, mailbox, pk_hash, member_pk,
                                          pointer, signed_ms, wake_seed, created, updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
            params![
                &id[..],
                &network[..],
                &token_hash[..],
                clamp_i64(counter),
                &mailbox[..],
                &pk_hash[..],
                &member_pk[..],
                pointer,
                clamp_i64(signed_ms),
                &wake_seed[..],
                clamp_i64(now)
            ],
        )?;
        Ok(n > 0)
    }

    fn hook_row_in(conn: &Connection, id: &[u8; 16]) -> rusqlite::Result<Option<HookRow>> {
        conn.query_row(
            "SELECT network, token_hash, counter, mailbox, pk_hash, member_pk, pointer, wake_seed, wake_regs, signed_ms
             FROM hooks WHERE id = ?1",
            [&id[..]],
            |r| {
                let b16 = |i: usize| -> rusqlite::Result<[u8; 16]> {
                    r.get::<_, Vec<u8>>(i)?
                        .try_into()
                        .map_err(|_| rusqlite::Error::InvalidColumnType(i, "blob16".into(), rusqlite::types::Type::Blob))
                };
                let b32 = |i: usize| -> rusqlite::Result<[u8; 32]> {
                    r.get::<_, Vec<u8>>(i)?
                        .try_into()
                        .map_err(|_| rusqlite::Error::InvalidColumnType(i, "blob32".into(), rusqlite::types::Type::Blob))
                };
                Ok(HookRow {
                    network: b16(0)?,
                    token_hash: b32(1)?,
                    counter: r.get::<_, i64>(2)? as u64,
                    mailbox: b32(3)?,
                    pk_hash: b32(4)?,
                    member_pk: b32(5)?,
                    pointer: r.get(6)?,
                    wake_seed: b32(7)?,
                    wake_regs: r.get(8)?,
                    signed_ms: r.get::<_, i64>(9)? as u64,
                })
            },
        )
        .optional()
    }

    /// The hook, if it exists.
    pub fn hook_get(&self, id: &[u8; 16]) -> rusqlite::Result<Option<HookRow>> {
        Self::hook_row_in(&self.conn(), id)
    }

    /// Replaces the pointer of `network`'s hook `id` (the caller verified the signatures) if
    /// `verdict`, given the stored pointer's JSON, allows it (`PointerRequest::accepts`:
    /// counter and chain rules, or the root's override). Judged and written in one
    /// transaction, so two re-points can't interleave.
    #[allow(clippy::too_many_arguments)]
    pub fn hook_repoint(
        &self,
        id: &[u8; 16],
        network: &[u8; 16],
        counter: u64,
        mailbox: &[u8; 32],
        pk_hash: &[u8; 32],
        member_pk: &[u8; 32],
        pointer: &[u8],
        signed_ms: u64,
        verdict: impl FnOnce(&[u8]) -> PointerVerdict,
        now: u64,
    ) -> rusqlite::Result<HookRepoint> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some(row) = Self::hook_row_in(&tx, id)? else {
            return Ok(HookRepoint::NotFound);
        };
        if row.network != *network {
            return Ok(HookRepoint::NotFound);
        }
        match verdict(&row.pointer) {
            PointerVerdict::Ok => {}
            PointerVerdict::Stale => return Ok(HookRepoint::Stale),
            PointerVerdict::Fork => return Ok(HookRepoint::Fork),
        }
        tx.execute(
            "UPDATE hooks SET counter = ?2, mailbox = ?3, pk_hash = ?4, member_pk = ?5, pointer = ?6, signed_ms = ?7,
                              updated = ?8
             WHERE id = ?1",
            params![
                &id[..],
                clamp_i64(counter),
                &mailbox[..],
                &pk_hash[..],
                &member_pk[..],
                pointer,
                clamp_i64(signed_ms),
                clamp_i64(now)
            ],
        )?;
        tx.commit()?;
        Ok(HookRepoint::Ok)
    }

    /// Deletes `network`'s hook `id`; with `only_if`, only while its stored pointer still has
    /// that counter and member key (the ones the deletion was signed for). False if nothing
    /// matched.
    pub fn hook_delete(&self, id: &[u8; 16], network: &[u8; 16], only_if: Option<(u64, [u8; 32])>) -> rusqlite::Result<bool> {
        let n = match only_if {
            None => self
                .conn()
                .execute("DELETE FROM hooks WHERE id = ?1 AND network = ?2", params![&id[..], &network[..]])?,
            Some((counter, member_pk)) => self.conn().execute(
                "DELETE FROM hooks WHERE id = ?1 AND network = ?2 AND counter = ?3 AND member_pk = ?4",
                params![&id[..], &network[..], clamp_i64(counter), &member_pk[..]],
            )?,
        };
        Ok(n > 0)
    }

    /// Appends a sealed entry for hook `id` into its epoch mailbox, if `token_hash` is the
    /// hook's, `pk_hash` is its pointer's, and it is under [`HOOK_SUBMITS_PER_MINUTE`] this
    /// minute. Counted, checked and appended in one transaction.
    pub fn hook_submit(
        &self,
        id: &[u8; 16],
        token_hash: &[u8; 32],
        pk_hash: &[u8; 32],
        payload: &[u8],
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<HookSubmit> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some(row) = Self::hook_row_in(&tx, id)? else {
            return Ok(HookSubmit::NotFound);
        };
        if row.token_hash != *token_hash {
            return Ok(HookSubmit::BadToken);
        }
        if row.pk_hash != *pk_hash {
            return Ok(HookSubmit::StaleKey);
        }
        let minute = (now / 60) as i64;
        let (had_minute, submits): (i64, i64) =
            tx.query_row("SELECT minute, submits FROM hooks WHERE id = ?1", [&id[..]], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let submits = if had_minute == minute { submits as u64 } else { 0 };
        if submits >= HOOK_SUBMITS_PER_MINUTE {
            return Ok(HookSubmit::RateLimited);
        }
        tx.execute(
            "UPDATE hooks SET minute = ?2, submits = ?3 WHERE id = ?1",
            params![&id[..], minute, (submits + 1) as i64],
        )?;
        let out = match Self::append_in(&tx, &row.mailbox, payload, false, true, MailboxKind::Signed, now, ttl)? {
            AppendOutcome::Appended { seq } => HookSubmit::Appended { seq },
            AppendOutcome::Full => return Ok(HookSubmit::Full),
            // Not join-signed, so never a conflict; the mailbox is created signed if new, and a
            // signed append takes over any other kind. Unreachable, but not an error.
            AppendOutcome::Conflict { .. } | AppendOutcome::WrongKind => return Ok(HookSubmit::Full),
        };
        // A network kept alive by its webhooks is in use (SPEC §6.1).
        tx.execute(
            "UPDATE networks SET last_day = ?2 WHERE id = ?1 AND last_day < ?2",
            params![&row.network[..], day(now)],
        )?;
        tx.commit()?;
        Ok(out)
    }

    /// Stores the wake registrations for hook `id` (postcard bytes, or None to clear).
    pub fn hook_set_wake(&self, id: &[u8; 16], network: &[u8; 16], regs: Option<&[u8]>, now: u64) -> rusqlite::Result<bool> {
        let n = self.conn().execute(
            "UPDATE hooks SET wake_regs = ?3, updated = ?4 WHERE id = ?1 AND network = ?2",
            params![&id[..], &network[..], regs, clamp_i64(now)],
        )?;
        Ok(n > 0)
    }

    /// Live entries with `seq > after`, ascending, at most `limit` entries and at most
    /// [`MAX_FETCH_BYTES`] of payload (always at least one entry); plus whether more exist.
    pub fn fetch(
        &self,
        id: &[u8; 32],
        after: u64,
        limit: u32,
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<(Vec<StoredEntry>, bool)> {
        self.fetch_within(id, after, limit, MAX_FETCH_BYTES, now, ttl)
    }

    /// [`Db::fetch`] with an explicit payload budget: a batch (SPEC §6.2, `POST /v2/fetch`)
    /// spreads one [`MAX_FETCH_BYTES`] over all its pages. At least one entry is returned
    /// whatever the budget, so a single oversize entry can't stall a cursor.
    pub fn fetch_within(
        &self,
        id: &[u8; 32],
        after: u64,
        limit: u32,
        max_bytes: usize,
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<(Vec<StoredEntry>, bool)> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT seq, payload FROM entries
             WHERE mailbox = ?1 AND seq > ?2 AND created > ?3
             ORDER BY seq LIMIT ?4",
        )?;
        let mut out = stmt
            .query_map(
                params![&id[..], clamp_i64(after), cutoff(now, ttl), limit as i64 + 1],
                |r| {
                    Ok(StoredEntry {
                        seq: r.get::<_, i64>(0)? as u64,
                        payload: r.get(1)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut more = out.len() > limit as usize;
        out.truncate(limit as usize);
        let mut bytes = 0usize;
        let mut keep = 0usize;
        for e in &out {
            if keep > 0 && bytes + e.payload.len() > max_bytes {
                break;
            }
            bytes += e.payload.len();
            keep += 1;
        }
        if keep < out.len() {
            out.truncate(keep);
            more = true;
        }
        Ok((out, more))
    }

    pub fn slot_put(&self, id: &[u8; 32], payload: &[u8], now: u64) -> rusqlite::Result<()> {
        self.conn().execute(
            "INSERT INTO slots (id, payload, updated) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET payload = excluded.payload, updated = excluded.updated",
            params![&id[..], payload, clamp_i64(now)],
        )?;
        Ok(())
    }

    pub fn slot_get(&self, id: &[u8; 32], now: u64, ttl: u64) -> rusqlite::Result<Option<Vec<u8>>> {
        self.conn()
            .query_row(
                "SELECT payload FROM slots WHERE id = ?1 AND updated > ?2",
                params![&id[..], cutoff(now, ttl)],
                |r| r.get(0),
            )
            .optional()
    }

    /// Adds one-time KeyPackages to an owner-bound store, replaces its last resort if one
    /// is given, and sets the hash of its claim token. The caller has checked the owner's
    /// signature.
    pub fn kp_deposit(
        &self,
        id: &[u8; 32],
        payloads: &[Vec<u8>],
        last_resort: Option<&[u8]>,
        claim_hash: &[u8; 32],
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<KpStatus> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut ins = tx.prepare_cached(
                "INSERT INTO kps (store, payload, created) VALUES (?1, ?2, ?3)",
            )?;
            for p in payloads {
                ins.execute(params![&id[..], p, clamp_i64(now)])?;
            }
        }
        // A row past its ttl starts over (its last resort is gone).
        tx.execute(
            "DELETE FROM kp_stores WHERE id = ?1 AND updated <= ?2",
            params![&id[..], cutoff(now, ttl)],
        )?;
        tx.execute(
            "INSERT INTO kp_stores (id, claim_hash, last_resort, updated) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET
                claim_hash = excluded.claim_hash,
                updated = excluded.updated,
                last_resort = COALESCE(excluded.last_resort, last_resort),
                last_resort_used = CASE WHEN excluded.last_resort IS NULL THEN last_resort_used ELSE 0 END",
            params![&id[..], &claim_hash[..], last_resort, clamp_i64(now)],
        )?;
        let status = Self::kp_status_in(&tx, id, now, ttl)?;
        tx.commit()?;
        Ok(status)
    }

    /// Hands out the oldest live one-time KeyPackage (removing it) while the store is under
    /// [`KP_CLAIMS_PER_HOUR`] this hour, and otherwise its last resort (keeping it). An
    /// owner-bound store needs `token_hash` to match; one from before takes any claim.
    pub fn kp_claim(
        &self,
        id: &[u8; 32],
        token_hash: Option<[u8; 32]>,
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<KpClaim> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        // (claim hash, last resort, claim hour, claims in it)
        type Row = (Vec<u8>, Option<Vec<u8>>, i64, i64);
        let store: Option<Row> = tx
            .query_row(
                "SELECT claim_hash, last_resort, claim_hour, claims FROM kp_stores
                 WHERE id = ?1 AND updated > ?2",
                params![&id[..], cutoff(now, ttl)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let hour = (now / 3600) as i64;
        let claims = match &store {
            Some((hash, ..)) if token_hash.is_none_or(|t| t[..] != hash[..]) => {
                return Ok(KpClaim::BadToken);
            }
            Some((_, _, h, n)) if *h == hour => *n as u64,
            _ => 0,
        };
        if claims < KP_CLAIMS_PER_HOUR {
            let row: Option<(i64, Vec<u8>)> = tx
                .query_row(
                    "SELECT n, payload FROM kps WHERE store = ?1 AND created > ?2 ORDER BY n LIMIT 1",
                    params![&id[..], cutoff(now, ttl)],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((n, payload)) = row {
                tx.execute("DELETE FROM kps WHERE n = ?1", [n])?;
                if store.is_some() {
                    tx.execute(
                        "UPDATE kp_stores SET claim_hour = ?2, claims = ?3 WHERE id = ?1",
                        params![&id[..], hour, (claims + 1) as i64],
                    )?;
                }
                tx.commit()?;
                return Ok(KpClaim::Found(payload));
            }
        }
        let Some((_, Some(last_resort), ..)) = store else {
            return Ok(KpClaim::Empty);
        };
        tx.execute("UPDATE kp_stores SET last_resort_used = 1 WHERE id = ?1", [&id[..]])?;
        tx.commit()?;
        Ok(KpClaim::Found(last_resort))
    }

    /// Puts KeyPackages into a store the way servers before owner-bound stores did: no row
    /// in `kp_stores`, so claims need no token (tests of what such stores still do).
    #[doc(hidden)]
    pub fn kp_deposit_legacy(&self, id: &[u8; 32], payloads: &[Vec<u8>], now: u64) -> rusqlite::Result<()> {
        let conn = self.conn();
        for p in payloads {
            conn.execute(
                "INSERT INTO kps (store, payload, created) VALUES (?1, ?2, ?3)",
                params![&id[..], p, clamp_i64(now)],
            )?;
        }
        Ok(())
    }

    /// The store's status, for its owner; also keeps an owner-bound store's row alive.
    pub fn kp_status(&self, id: &[u8; 32], now: u64, ttl: u64) -> rusqlite::Result<KpStatus> {
        let conn = self.conn();
        conn.execute(
            "UPDATE kp_stores SET updated = ?2 WHERE id = ?1 AND updated > ?3",
            params![&id[..], clamp_i64(now), cutoff(now, ttl)],
        )?;
        Self::kp_status_in(&conn, id, now, ttl)
    }

    fn kp_status_in(conn: &Connection, id: &[u8; 32], now: u64, ttl: u64) -> rusqlite::Result<KpStatus> {
        let count = conn
            .query_row(
                "SELECT COUNT(*) FROM kps WHERE store = ?1 AND created > ?2",
                params![&id[..], cutoff(now, ttl)],
                |r| r.get::<_, i64>(0),
            )
            .map(|c| c as u64)?;
        let lr: Option<(bool, bool)> = conn
            .query_row(
                "SELECT last_resort IS NOT NULL, last_resort_used FROM kp_stores
                 WHERE id = ?1 AND updated > ?2",
                params![&id[..], cutoff(now, ttl)],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()?;
        let (last_resort, used) = lr.unwrap_or_default();
        Ok(KpStatus { count, last_resort, last_resort_used: last_resort && used })
    }

    /// Deletes everything past its TTL. Mailbox seq counters go only after a second ttl
    /// with no appends, so a mailbox reused within that window continues its seq. Also
    /// drops expired tickets and invite keys, network keys past their rekey window, and
    /// networks (with their keys) not written to for `idle_days`.
    pub fn sweep(&self, now: u64, ttl: u64, idle_days: u64) -> rusqlite::Result<SweepStats> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let c = cutoff(now, ttl);
        let idle = day(now) - idle_days.min(1_000_000) as i64;
        let networks = tx.execute("DELETE FROM networks WHERE last_day < ?1", [idle])?;
        let stats = SweepStats {
            entries: tx.execute("DELETE FROM entries WHERE created <= ?1", [c])?,
            slots: tx.execute("DELETE FROM slots WHERE updated <= ?1", [c])?,
            kps: tx.execute("DELETE FROM kps WHERE created <= ?1", [c])?
                + tx.execute("DELETE FROM kp_stores WHERE updated <= ?1", [c])?,
            mailboxes: tx.execute(
                "DELETE FROM mailboxes WHERE last_append <= ?1",
                [cutoff(now, ttl.saturating_mul(2))],
            )?,
            tickets: tx.execute(
                "DELETE FROM tickets WHERE created <= ?1",
                [cutoff(now, TICKET_TTL_SECS)],
            )?,
            networks,
            keys: tx.execute(
                "DELETE FROM net_keys WHERE (expires IS NOT NULL AND expires <= ?1)
                    OR network NOT IN (SELECT id FROM networks)",
                [cutoff(now, REKEY_WINDOW_SECS)],
            )?,
            invites: tx.execute("DELETE FROM invites WHERE expires <= ?1", [clamp_i64(now)])?,
            // A hook lives as long as its network (SPEC §8.12): it goes with the network.
            hooks: tx.execute("DELETE FROM hooks WHERE network NOT IN (SELECT id FROM networks)", [])?,
        };
        tx.commit()?;
        Ok(stats)
    }

    // ---------------------------------------------------------------------------------
    // admission and auth (SPEC §6.3)
    // ---------------------------------------------------------------------------------

    /// Stores a ticket's hash (the ticket itself is printed once and never stored).
    pub fn ticket_add(&self, hash: &[u8; 32], now: u64) -> rusqlite::Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO tickets (hash, created) VALUES (?1, ?2)",
            params![&hash[..], clamp_i64(now)],
        )?;
        Ok(())
    }

    /// Unused, unexpired tickets.
    pub fn ticket_count(&self, now: u64) -> rusqlite::Result<u64> {
        self.conn()
            .query_row(
                "SELECT COUNT(*) FROM tickets WHERE created > ?1",
                [cutoff(now, TICKET_TTL_SECS)],
                |r| r.get::<_, i64>(0),
            )
            .map(|c| c as u64)
    }

    /// Redeems a ticket: deletes it and creates a network with `key_hash` as its first key.
    /// `None` if the ticket is unknown, used or expired.
    pub fn network_create(
        &self,
        ticket_hash: &[u8; 32],
        key_hash: &[u8; 32],
        network: &[u8; 16],
        now: u64,
    ) -> rusqlite::Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let used = tx.execute(
            "DELETE FROM tickets WHERE hash = ?1 AND created > ?2",
            params![&ticket_hash[..], cutoff(now, TICKET_TTL_SECS)],
        )?;
        if used == 0 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO networks (id, last_day) VALUES (?1, ?2)",
            params![&network[..], day(now)],
        )?;
        tx.execute(
            "INSERT INTO net_keys (network, hash, expires) VALUES (?1, ?2, NULL)",
            params![&network[..], &key_hash[..]],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn key_state(&self, network: &[u8; 16], hash: &[u8; 32], now: u64) -> rusqlite::Result<KeyState> {
        Self::key_state_in(&self.conn(), network, hash, now)
    }

    fn key_state_in(
        conn: &Connection,
        network: &[u8; 16],
        hash: &[u8; 32],
        now: u64,
    ) -> rusqlite::Result<KeyState> {
        let row: Option<Option<i64>> = conn
            .query_row(
                "SELECT k.expires FROM net_keys k JOIN networks n ON n.id = k.network
                 WHERE k.network = ?1 AND k.hash = ?2",
                params![&network[..], &hash[..]],
                |r| r.get(0),
            )
            .optional()?;
        let now = clamp_i64(now);
        Ok(match row {
            None => KeyState::Invalid,
            Some(None) => KeyState::Valid { expires: None },
            Some(Some(e)) if e > now => KeyState::Valid {
                expires: Some(e as u64),
            },
            Some(Some(e)) if e + REKEY_WINDOW_SECS as i64 > now => KeyState::Rekey,
            Some(Some(_)) => KeyState::Invalid,
        })
    }

    /// Hashes of the network's keys that are still known at `now` (writing or in their rekey
    /// window), for `POST /v2/n/{net}/key/probe`. Empty for an unknown network.
    pub fn live_key_hashes(&self, network: &[u8; 16], now: u64) -> rusqlite::Result<Vec<[u8; 32]>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT k.hash, k.expires FROM net_keys k JOIN networks n ON n.id = k.network
             WHERE k.network = ?1",
        )?;
        let now = clamp_i64(now);
        let rows = st.query_map(params![&network[..]], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<i64>>(1)?))
        })?;
        let mut out = vec![];
        for row in rows {
            let (hash, expires) = row?;
            let live = match expires {
                None => true,
                Some(e) => e + REKEY_WINDOW_SECS as i64 > now,
            };
            if live && let Ok(h) = <[u8; 32]>::try_from(hash.as_slice()) {
                out.push(h);
            }
        }
        Ok(out)
    }

    /// Records a write to the network (day granularity).
    pub fn network_touch(&self, network: &[u8; 16], now: u64) -> rusqlite::Result<()> {
        self.conn().execute(
            "UPDATE networks SET last_day = ?2 WHERE id = ?1 AND last_day < ?2",
            params![&network[..], day(now)],
        )?;
        Ok(())
    }

    /// Adds `next` as a successor of `key` (SPEC §7.4). The first successor starts `key`'s
    /// grace. Returns false if `key` may not register successors (unknown or past its rekey
    /// window).
    pub fn key_rotate(
        &self,
        network: &[u8; 16],
        key: &[u8; 32],
        next: &[u8; 32],
        now: u64,
    ) -> rusqlite::Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let state = Self::key_state_in(&tx, network, key, now)?;
        if state == KeyState::Invalid {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR IGNORE INTO net_keys (network, hash, expires) VALUES (?1, ?2, NULL)",
            params![&network[..], &next[..]],
        )?;
        if key != next {
            tx.execute(
                "UPDATE net_keys SET expires = ?3 WHERE network = ?1 AND hash = ?2 AND expires IS NULL",
                params![&network[..], &key[..], clamp_i64(now.saturating_add(KEY_GRACE_SECS))],
            )?;
        }
        tx.execute(
            "UPDATE networks SET last_day = ?2 WHERE id = ?1 AND last_day < ?2",
            params![&network[..], day(now)],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Lets the invite key with hash `hash` append to `mailbox` until `expires`. Returns
    /// false if another key is registered for that mailbox and hasn't expired: the first
    /// registration (the op who made the link) keeps it, so a holder of some other
    /// network's key can't take over or revoke an invite whose mailbox ID leaked (a proxy
    /// log, say). Re-registering the same key refreshes its expiry.
    pub fn invite_register(
        &self,
        mailbox: &[u8; 32],
        hash: &[u8; 32],
        expires: u64,
        now: u64,
    ) -> rusqlite::Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        // A mailbox a network writes through its scope is not up for registration.
        let scoped = tx
            .query_row(
                "SELECT 1 FROM mailboxes WHERE id = ?1 AND kind IN (?2, ?3)",
                params![&mailbox[..], MailboxKind::Scoped as i64, MailboxKind::Signed as i64],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if scoped {
            return Ok(false);
        }
        let n = tx.execute(
            "INSERT INTO invites (mailbox, hash, expires) VALUES (?1, ?2, ?3)
             ON CONFLICT (mailbox) DO UPDATE SET hash = excluded.hash, expires = excluded.expires
             WHERE invites.hash = excluded.hash OR invites.expires <= ?4",
            params![&mailbox[..], &hash[..], clamp_i64(expires), clamp_i64(now)],
        )?;
        tx.commit()?;
        Ok(n > 0)
    }

    /// Runs one statement as is. For tests that set up states the API can't produce (a
    /// database from an older server, say); nothing in the server calls it.
    #[doc(hidden)]
    pub fn raw_execute(&self, sql: &str, params: &[&dyn rusqlite::ToSql]) -> rusqlite::Result<usize> {
        self.conn().execute(sql, params)
    }

    pub fn invite_ok(&self, mailbox: &[u8; 32], hash: &[u8; 32], now: u64) -> rusqlite::Result<bool> {
        self.conn()
            .query_row(
                "SELECT 1 FROM invites WHERE mailbox = ?1 AND hash = ?2 AND expires > ?3",
                params![&mailbox[..], &hash[..], clamp_i64(now)],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
    }

    pub fn invite_revoke(&self, mailbox: &[u8; 32]) -> rusqlite::Result<()> {
        self.conn()
            .execute("DELETE FROM invites WHERE mailbox = ?1", [&mailbox[..]])?;
        Ok(())
    }

    /// Every stored blob, for tests that check nothing readable leaked into storage.
    pub fn all_blobs(&self) -> rusqlite::Result<Vec<Vec<u8>>> {
        let conn = self.conn();
        let mut out = Vec::new();
        for sql in [
            "SELECT payload FROM entries",
            "SELECT payload FROM slots",
            "SELECT payload FROM kps",
            "SELECT id FROM mailboxes",
            "SELECT id FROM slots",
            "SELECT store FROM kps",
            "SELECT id FROM kp_stores",
            "SELECT claim_hash FROM kp_stores",
            "SELECT last_resort FROM kp_stores WHERE last_resort IS NOT NULL",
            "SELECT hash FROM tickets",
            "SELECT id FROM networks",
            "SELECT network FROM net_keys",
            "SELECT hash FROM net_keys",
            "SELECT mailbox FROM invites",
            "SELECT hash FROM invites",
            "SELECT id FROM hooks",
            "SELECT network FROM hooks",
            "SELECT token_hash FROM hooks",
            "SELECT mailbox FROM hooks",
            "SELECT pk_hash FROM hooks",
            "SELECT member_pk FROM hooks",
            "SELECT pointer FROM hooks",
            "SELECT wake_seed FROM hooks",
            "SELECT wake_regs FROM hooks WHERE wake_regs IS NOT NULL",
        ] {
            let mut stmt = conn.prepare(sql)?;
            for b in stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))? {
                out.push(b?);
            }
        }
        Ok(out)
    }
}
