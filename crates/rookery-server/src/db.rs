//! SQLite storage for the three opaque namespaces (SPEC §6.1): append logs (mailboxes),
//! single-value slots and key-package stores. Everything is keyed by raw 32-byte IDs; the
//! server has no other notion of identity.
//!
//! Times are whole seconds from the injected [`crate::Clock`]. An object is alive while
//! `now < written + ttl`, i.e. `written > now - ttl`. Reads filter on that, so expiry is
//! exact even between sweeps.

use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};

const SCHEMA: &str = "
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
-- At most one commit per mailbox, enforced by the database as well as by the check in
-- `append` (SPEC §6.2 commit ordering).
CREATE UNIQUE INDEX IF NOT EXISTS entries_one_commit ON entries (mailbox) WHERE is_commit = 1;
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
";

/// Result of [`Db::append`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppendOutcome {
    Appended { seq: u64 },
    /// `commit: true` but the mailbox already holds a commit at `commit_seq`.
    Conflict { commit_seq: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEntry {
    pub seq: u64,
    pub payload: Vec<u8>,
    pub commit: bool,
}

/// Rows removed by one [`Db::sweep`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SweepStats {
    pub entries: usize,
    pub slots: usize,
    pub kps: usize,
    pub mailboxes: usize,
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
    pub fn open(path: &str) -> rusqlite::Result<Self> {
        let conn = if path == ":memory:" {
            Connection::open_in_memory()?
        } else {
            let c = Connection::open(path)?;
            c.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
            c.pragma_update(None, "synchronous", "NORMAL")?;
            c
        };
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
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

    /// Appends to a mailbox. With `commit`, atomically refuses if the mailbox already has a
    /// commit entry. The check, the seq bump and the insert happen in one transaction under
    /// the connection lock, so concurrent commits get exactly one winner.
    pub fn append(
        &self,
        id: &[u8; 32],
        payload: &[u8],
        commit: bool,
        now: u64,
    ) -> rusqlite::Result<AppendOutcome> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if commit {
            let existing: Option<i64> = tx
                .query_row(
                    "SELECT seq FROM entries WHERE mailbox = ?1 AND is_commit = 1",
                    [&id[..]],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(s) = existing {
                return Ok(AppendOutcome::Conflict {
                    commit_seq: s as u64,
                });
            }
        }
        let last: Option<i64> = tx
            .query_row(
                "SELECT last_seq FROM mailboxes WHERE id = ?1",
                [&id[..]],
                |r| r.get(0),
            )
            .optional()?;
        let seq = last.unwrap_or(0) + 1;
        let now = clamp_i64(now);
        tx.execute(
            "INSERT INTO mailboxes (id, last_seq, last_append) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET last_seq = excluded.last_seq,
                                            last_append = excluded.last_append",
            params![&id[..], seq, now],
        )?;
        tx.execute(
            "INSERT INTO entries (mailbox, seq, payload, is_commit, created)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![&id[..], seq, payload, commit, now],
        )?;
        tx.commit()?;
        Ok(AppendOutcome::Appended { seq: seq as u64 })
    }

    /// Live entries with `seq > after`, ascending, at most `limit`; plus whether more exist.
    pub fn fetch(
        &self,
        id: &[u8; 32],
        after: u64,
        limit: u32,
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<(Vec<StoredEntry>, bool)> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT seq, payload, is_commit FROM entries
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
                        commit: r.get(2)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = out.len() > limit as usize;
        out.truncate(limit as usize);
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

    /// Adds key packages to a store and returns its live count.
    pub fn kp_deposit(
        &self,
        id: &[u8; 32],
        payloads: &[Vec<u8>],
        now: u64,
        ttl: u64,
    ) -> rusqlite::Result<u64> {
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
        let count = Self::kp_count_in(&tx, id, now, ttl)?;
        tx.commit()?;
        Ok(count)
    }

    /// Removes and returns the oldest live key package, atomically.
    pub fn kp_claim(&self, id: &[u8; 32], now: u64, ttl: u64) -> rusqlite::Result<Option<Vec<u8>>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let row: Option<(i64, Vec<u8>)> = tx
            .query_row(
                "SELECT n, payload FROM kps WHERE store = ?1 AND created > ?2 ORDER BY n LIMIT 1",
                params![&id[..], cutoff(now, ttl)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((n, payload)) = row else {
            return Ok(None);
        };
        tx.execute("DELETE FROM kps WHERE n = ?1", [n])?;
        tx.commit()?;
        Ok(Some(payload))
    }

    pub fn kp_count(&self, id: &[u8; 32], now: u64, ttl: u64) -> rusqlite::Result<u64> {
        Self::kp_count_in(&self.conn(), id, now, ttl)
    }

    fn kp_count_in(conn: &Connection, id: &[u8; 32], now: u64, ttl: u64) -> rusqlite::Result<u64> {
        conn.query_row(
            "SELECT COUNT(*) FROM kps WHERE store = ?1 AND created > ?2",
            params![&id[..], cutoff(now, ttl)],
            |r| r.get::<_, i64>(0),
        )
        .map(|c| c as u64)
    }

    /// Deletes everything past its TTL. Mailbox seq counters go only after a second ttl
    /// with no appends, so a mailbox reused within that window continues its seq.
    pub fn sweep(&self, now: u64, ttl: u64) -> rusqlite::Result<SweepStats> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let c = cutoff(now, ttl);
        let stats = SweepStats {
            entries: tx.execute("DELETE FROM entries WHERE created <= ?1", [c])?,
            slots: tx.execute("DELETE FROM slots WHERE updated <= ?1", [c])?,
            kps: tx.execute("DELETE FROM kps WHERE created <= ?1", [c])?,
            mailboxes: tx.execute(
                "DELETE FROM mailboxes WHERE last_append <= ?1",
                [cutoff(now, ttl.saturating_mul(2))],
            )?,
        };
        tx.commit()?;
        Ok(stats)
    }

    /// Every stored blob, for tests that check nothing readable leaked into storage.
    pub fn all_blobs(&self) -> rusqlite::Result<Vec<Vec<u8>>> {
        let conn = self.conn();
        let mut out = Vec::new();
        for sql in [
            "SELECT payload FROM entries",
            "SELECT payload FROM slots",
            "SELECT payload FROM kps",
        ] {
            let mut stmt = conn.prepare(sql)?;
            for b in stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))? {
                out.push(b?);
            }
        }
        Ok(out)
    }
}
