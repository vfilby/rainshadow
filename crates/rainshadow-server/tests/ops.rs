//! Operating the server: schema migrations, backups and the router's limits and headers.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use rainshadow_proto::api::ServerInfo;
use rainshadow_server::db::SCHEMA_VERSION;
use rainshadow_server::{AppState, Db, ServerConfig, SystemClock, router};
use tower::ServiceExt;

/// A fresh path in a fresh temp dir; the dir is removed on drop. `tempfile` creates the
/// dir with a unique random name, so tests running in parallel never share one (#51).
struct TempDb {
    _tmp: tempfile::TempDir,
    dir: std::path::PathBuf,
    path: String,
}

impl TempDb {
    fn new() -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("rainshadow-ops-")
            .tempdir()
            .unwrap();
        let dir = tmp.path().to_path_buf();
        let path = dir.join("s.db").to_str().unwrap().to_string();
        Self {
            _tmp: tmp,
            dir,
            path,
        }
    }

    fn backups(&self) -> Vec<String> {
        std::fs::read_dir(&self.dir)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".bak"))
            .collect()
    }

    fn set_user_version(&self, v: u32) {
        let c = rusqlite::Connection::open(&self.path).unwrap();
        c.pragma_update(None, "user_version", v).unwrap();
    }

    /// Turn a current database into what a server from before schema versioning wrote:
    /// `user_version` 0 and none of the columns later migrations add.
    fn make_unversioned(&self) {
        let c = rusqlite::Connection::open(&self.path).unwrap();
        c.execute_batch(
            "DROP INDEX entries_digest; ALTER TABLE entries DROP COLUMN digest;
             ALTER TABLE mailboxes DROP COLUMN kind",
        )
        .unwrap();
        c.execute_batch("DROP INDEX entries_hooks; ALTER TABLE entries DROP COLUMN is_hook").unwrap();
        c.pragma_update(None, "user_version", 0u32).unwrap();
    }

    /// Turn a current database into what a server at schema 2 (before signed epoch
    /// mailboxes) wrote.
    fn make_schema_2(&self) {
        let c = rusqlite::Connection::open(&self.path).unwrap();
        // Undo what schemas 3 and 5 added to `entries` (4 and 5's tables are created
        // idempotently, so they may stay).
        c.execute_batch(
            "DROP INDEX entries_digest; ALTER TABLE entries DROP COLUMN digest;
             DROP INDEX entries_hooks; ALTER TABLE entries DROP COLUMN is_hook",
        )
        .unwrap();
        c.pragma_update(None, "user_version", 2u32).unwrap();
    }
}

/// A database from before signed epoch mailboxes (schema 2) keeps everything: its
/// mailboxes, their seq counters, and entries flagged as commits, which stay readable but
/// count toward nothing.
#[test]
fn schema_2_database_migrates_to_signed_epochs() {
    use rainshadow_proto::api::MAX_JOINS_PER_MAILBOX;
    use rainshadow_server::db::{AppendOutcome, MailboxKind};
    let t = TempDb::new();
    let (old, now, ttl) = ([1u8; 32], 1_000, 100);
    {
        // An app message and a commit, as a schema-2 server stored them.
        let db = Db::open(&t.path).unwrap();
        db.append(&old, b"app", false, MailboxKind::Scoped, now, ttl).unwrap();
        db.raw_execute(
            "INSERT INTO entries (mailbox, seq, payload, is_commit, created) VALUES (?1, 2, ?2, 1, ?3)",
            &[&&old[..], &&b"commit"[..], &(now as i64)],
        )
        .unwrap();
        db.raw_execute("UPDATE mailboxes SET last_seq = 2", &[]).unwrap();
    }
    t.make_schema_2();

    let db = Db::open(&t.path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    assert!(t.backups()[0].starts_with("s.db.schema2-"), "{:?}", t.backups());
    let (entries, _) = db.fetch(&old, 0, 10, now, ttl).unwrap();
    assert_eq!(entries.iter().map(|e| e.payload.clone()).collect::<Vec<_>>(), vec![b"app".to_vec(), b"commit".to_vec()]);
    // The legacy mailbox goes on as a plain one.
    assert_eq!(
        db.append(&old, b"more", false, MailboxKind::Scoped, now, ttl).unwrap(),
        AppendOutcome::Appended { seq: 3 }
    );
    // Signed mailboxes work, the join cap ignores old commit flags, replays are answered.
    let new = [2u8; 32];
    for i in 0..MAX_JOINS_PER_MAILBOX {
        let r = db.append(&new, &[i as u8], true, MailboxKind::Signed, now, ttl).unwrap();
        assert_eq!(r, AppendOutcome::Appended { seq: i + 1 });
    }
    assert!(matches!(
        db.append(&new, b"x", true, MailboxKind::Signed, now, ttl).unwrap(),
        AppendOutcome::Conflict { commit_seq: 1 }
    ));
    assert_eq!(
        db.append(&new, &[0], false, MailboxKind::Signed, now, ttl).unwrap(),
        AppendOutcome::Appended { seq: 1 }
    );
}

#[test]
fn fresh_database_is_current_private_and_not_backed_up() {
    let t = TempDb::new();
    let db = Db::open(&t.path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    assert!(t.backups().is_empty());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&t.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn unversioned_database_is_backed_up_then_adopted() {
    let t = TempDb::new();
    {
        let db = Db::open(&t.path).unwrap();
        db.meta_set("note", "kept").unwrap();
    }
    // What a server from before schema versioning left behind.
    t.make_unversioned();

    let db = Db::open(&t.path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(db.meta_get("note").unwrap().as_deref(), Some("kept"));
    let backups = t.backups();
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert!(backups[0].starts_with("s.db.schema0-"), "{backups:?}");

    // The backup is the database as it was: still unversioned, data intact.
    let bak = t.dir.join(&backups[0]);
    let c = rusqlite::Connection::open(&bak).unwrap();
    let v: u32 = c
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(v, 0);
    let note: String = c
        .query_row("SELECT v FROM meta WHERE k = 'note'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(note, "kept");

    // Opening again migrates nothing and backs up nothing.
    drop(db);
    Db::open(&t.path).unwrap();
    assert_eq!(t.backups().len(), 1);
}

#[test]
fn database_from_a_newer_server_is_refused() {
    let t = TempDb::new();
    Db::open(&t.path).unwrap();
    t.set_user_version(SCHEMA_VERSION + 1);
    let err = Db::open(&t.path).err().expect("refused").to_string();
    assert!(err.contains("newer rainshadow-server"), "{err}");
}

#[test]
fn online_backup_copies_and_never_overwrites() {
    let t = TempDb::new();
    let db = Db::open(&t.path).unwrap();
    db.meta_set("note", "copied").unwrap();
    let dest = t.dir.join("copy.db").to_str().unwrap().to_string();

    // While `db` is still open, as with a running server.
    Db::backup(&t.path, &dest).unwrap();
    let copy = Db::open(&dest).unwrap();
    assert_eq!(copy.meta_get("note").unwrap().as_deref(), Some("copied"));

    assert!(Db::backup(&t.path, &dest).is_err(), "must not overwrite");
    assert!(Db::backup(&t.dir.join("missing.db").to_string_lossy(), "x").is_err());
}

#[tokio::test]
async fn responses_are_uncacheable_and_report_the_release() {
    let app = router(AppState::new(
        Db::open(":memory:").unwrap(),
        ServerConfig::default(),
        SystemClock,
    ));
    let r = app
        .oneshot(Request::get("/v2/info").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let body = r.into_body().collect().await.unwrap().to_bytes();
    let info: ServerInfo = serde_json::from_slice(&body).unwrap();
    assert_eq!(info.version.as_deref(), Some(rainshadow_version::VERSION));

    // Errors carry the headers too.
    let app = router(AppState::new(
        Db::open(":memory:").unwrap(),
        ServerConfig::default(),
        SystemClock,
    ));
    let r = app
        .oneshot(Request::get("/nope").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
}

#[test]
fn old_server_info_without_version_still_parses() {
    let info: ServerInfo = serde_json::from_str(
        r#"{"software":"rainshadow","protocol":"v3","ttl_secs":1,"max_payload":1}"#,
    )
    .unwrap();
    assert_eq!(info.version, None);
}
