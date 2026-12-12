//! Operating the server: schema migrations, backups and the router's limits and headers.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use rainshadow_proto::api::ServerInfo;
use rainshadow_server::db::SCHEMA_VERSION;
use rainshadow_server::{AppState, Db, ServerConfig, SystemClock, router};
use tower::ServiceExt;

/// A fresh path in a fresh temp dir; the dir is removed on drop.
struct TempDb {
    dir: std::path::PathBuf,
    path: String,
}

impl TempDb {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rainshadow-ops-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.db").to_str().unwrap().to_string();
        Self { dir, path }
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
        c.execute_batch("ALTER TABLE mailboxes DROP COLUMN kind").unwrap();
        c.pragma_update(None, "user_version", 0u32).unwrap();
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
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
        r#"{"software":"rainshadow","protocol":"v2","ttl_secs":1,"max_payload":1}"#,
    )
    .unwrap();
    assert_eq!(info.version, None);
}
