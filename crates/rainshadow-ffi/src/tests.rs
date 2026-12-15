//! Through the C ABI, the way Swift uses it: `rs_init` + `rs_call` with real callbacks,
//! against an in-process `rainshadow-server` over HTTP.

use std::ffi::{CString, c_void};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rainshadow_server::{AppState, Clock, Db, ServerConfig, SystemClock};
use serde_json::{Value, json};

use super::*;

const PASSCODE: &str = "salish sea after dark";

/// `set_biometric_availability` is process-wide (Android's answer is kept in a static), so
/// the tests that set it take turns.
static BIOMETRIC_HOST: Mutex<()> = Mutex::new(());

type Reply = (bool, Vec<u8>);

extern "C" fn on_done(ctx: *mut c_void, ok: bool, data: *const u8, len: usize) {
    let tx = unsafe { Box::from_raw(ctx as *mut mpsc::Sender<Reply>) };
    let bytes = if len == 0 { vec![] } else { unsafe { std::slice::from_raw_parts(data, len) }.to_vec() };
    let _ = tx.send((ok, bytes));
}

extern "C" fn on_event(ctx: *mut c_void, _ok: bool, data: *const u8, len: usize) {
    let events = unsafe { &*(ctx as *const Mutex<Vec<Value>>) };
    let v = serde_json::from_slice(unsafe { std::slice::from_raw_parts(data, len) }).unwrap();
    events.lock().unwrap().push(v);
}

struct App {
    h: *const Handle,
    events: &'static Mutex<Vec<Value>>,
    _dir: tempfile::TempDir,
}

// The handle is only read, and the FFI is thread-safe (Swift calls it from any thread).
unsafe impl Send for App {}
unsafe impl Sync for App {}

impl App {
    fn new() -> App {
        let dir = tempfile::tempdir().unwrap();
        let data = CString::new(dir.path().join("data").to_str().unwrap()).unwrap();
        let events: &'static Mutex<Vec<Value>> = Box::leak(Box::new(Mutex::new(vec![])));
        let h = unsafe { rs_init(data.as_ptr(), 100, on_event, events as *const _ as *mut c_void) };
        assert!(!h.is_null());
        App { h, events, _dir: dir }
    }

    fn raw(&self, method: &str, args: Value, body: &[u8]) -> Reply {
        let (tx, rx) = mpsc::channel::<Reply>();
        let ctx = Box::into_raw(Box::new(tx)) as *mut c_void;
        let m = CString::new(method).unwrap();
        let a = serde_json::to_vec(&args).unwrap();
        unsafe { rs_call(self.h, m.as_ptr(), a.as_ptr(), a.len(), body.as_ptr(), body.len(), on_done, ctx) };
        rx.recv_timeout(Duration::from_secs(30)).expect("callback")
    }

    fn call(&self, method: &str, args: Value) -> Value {
        let (ok, b) = self.raw(method, args, &[]);
        let v: Value = serde_json::from_slice(&b).unwrap();
        assert!(ok, "{method} failed: {v}");
        v
    }

    fn err(&self, method: &str, args: Value) -> Value {
        self.err_with_args(method, args, &[])
    }

    fn err_with_args(&self, method: &str, args: Value, body: &[u8]) -> Value {
        let (ok, b) = self.raw(method, args, body);
        let v: Value = serde_json::from_slice(&b).unwrap();
        assert!(!ok, "{method} should have failed, got {v}");
        v
    }

    /// A call whose secret (a passcode, a wrapping key) goes as the body, as the apps send it.
    fn call_with(&self, method: &str, body: &[u8]) -> Value {
        let (ok, b) = self.raw(method, json!({}), body);
        let v: Value = serde_json::from_slice(&b).unwrap();
        assert!(ok, "{method} failed: {v}");
        v
    }

    fn err_with(&self, method: &str, body: &[u8]) -> Value {
        self.err_with_args(method, json!({}), body)
    }

    fn wait_event(&self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(v) = self.events.lock().unwrap().iter().find(|e| pred(e)) {
                return v.clone();
            }
            assert!(Instant::now() < end, "no {what} event; got {:?}", self.events.lock().unwrap());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// A server on its own runtime thread (the FFI runs its own runtime).
fn start_server() -> String {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let dir = tempfile::tempdir().unwrap();
            let db = Db::open(dir.path().join("s.db").to_str().unwrap()).unwrap();
            let ticket = rainshadow_server::mint_ticket(&db, SystemClock.now()).unwrap();
            let state = AppState::new(
                db,
                ServerConfig {
                    ttl_secs: rainshadow_server::DEFAULT_TTL_SECS,
                    network_idle_days: rainshadow_server::DEFAULT_NETWORK_IDLE_DAYS,
                    debug_log_ids: false,
                    ..Default::default()
                },
                SystemClock,
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let link = rainshadow_proto::invite::CreateLink::new(&url, &ticket).unwrap().to_url();
            tx.send(link).unwrap();
            axum::serve(listener, rainshadow_server::router(state)).await.unwrap();
            drop(dir);
        });
    });
    rx.recv().unwrap()
}

#[test]
fn lifecycle_setup_lock_unlock_erase() {
    let _host = BIOMETRIC_HOST.lock().unwrap_or_else(|e| e.into_inner());
    let app = App::new();
    assert_eq!(app.call("app_info", json!({}))["phase"], "setup");
    // Nothing runs before setup.
    assert_eq!(app.err("networks", json!({}))["kind"], "locked");
    assert_eq!(app.err_with("setup", "short".as_bytes())["kind"], "invalid");
    let info = app.call_with("setup", PASSCODE.as_bytes());
    assert_eq!(info["phase"], "running");
    assert_eq!(app.call("networks", json!({})), json!([]));
    // Setting up twice is refused.
    assert_eq!(app.err_with("setup", PASSCODE.as_bytes())["kind"], "invalid");

    assert_eq!(app.call("lock", json!({}))["phase"], "locked");
    assert_eq!(app.err("networks", json!({}))["kind"], "locked");
    assert_eq!(app.err_with("unlock", "wrong passcode".as_bytes())["kind"], "wrong_passcode");
    assert_eq!(app.call_with("unlock", PASSCODE.as_bytes())["phase"], "running");

    // Typos in argument names fail loudly; unknown methods too.
    assert_eq!(app.err("set_nick", json!({"network": "00", "nik": "x"}))["kind"], "invalid");
    assert_eq!(app.err("no_such_method", json!({}))["kind"], "invalid");
    // Biometric unlock isn't available off iOS until the app says the device can do it, and
    // says so.
    assert_eq!(app.err("set_biometric", json!({"enabled": true}))["kind"], "biometric");
    assert_eq!(app.err("enable_biometric_key", json!({}))["kind"], "biometric");

    // Android's way: the app checks the device, gets the wrapping key once to seal in the
    // Keystore, and hands it back to unlock.
    let info = app.call("set_biometric_availability", json!({"available": true}));
    assert_eq!((info["biometric_available"].clone(), info["biometric_unlock"].clone()), (json!(true), json!(false)));
    // The key comes back as raw bytes (not JSON, so Kotlin never holds it in a String):
    // 32 key bytes, then `{"account":…}`.
    let (ok, k) = app.raw("enable_biometric_key", json!({}), &[]);
    assert!(ok, "{}", String::from_utf8_lossy(&k));
    assert!(k.len() > 32);
    // ...and goes back as raw bytes too: the call's body, never a JSON string.
    let kek = k[..32].to_vec();
    let account: Value = serde_json::from_slice(&k[32..]).unwrap();
    assert!(!account["account"].as_str().unwrap().is_empty());
    assert_eq!(app.call("app_info", json!({}))["biometric_unlock"], true);
    assert_eq!(app.call("lock", json!({}))["biometric_unlock"], true);
    assert_eq!(app.err_with("unlock_biometric", &[7u8; 32])["kind"], "biometric");
    assert_eq!(app.err_with("unlock_biometric", &[7u8; 31])["kind"], "biometric");
    assert_eq!(app.err_with("unlock_biometric", &[])["kind"], "biometric");
    assert_eq!(app.call_with("unlock_biometric", &kek)["phase"], "running");
    assert_eq!(app.call("set_biometric", json!({"enabled": false}))["biometric_unlock"], false);
    app.call("lock", json!({}));
    assert_eq!(app.err_with("unlock_biometric", &kek)["kind"], "invalid");
    assert_eq!(app.call_with("unlock", PASSCODE.as_bytes())["phase"], "running");
    let info = app.call("set_biometric_availability", json!({"available": false, "reason": "no sensor"}));
    assert_eq!(info["biometric_unavailable_reason"], "no sensor");

    // Erasing needs the passcode.
    assert_eq!(app.err_with("erase_all", "wrong passcode".as_bytes())["kind"], "wrong_passcode");
    assert_eq!(app.call("app_info", json!({}))["phase"], "running");
    assert_eq!(app.call_with("erase_all", PASSCODE.as_bytes())["phase"], "setup");
}

/// Declining a passcode (SPEC §9.1): plaintext files that open without one, a passcode added
/// and removed again from Settings, and erasing without one.
#[test]
fn lifecycle_without_passcode() {
    let _host = BIOMETRIC_HOST.lock().unwrap_or_else(|e| e.into_inner());
    let app = App::new();
    assert_eq!(app.call("app_info", json!({}))["phase"], "setup");
    let info = app.call("open_plain", json!({}));
    assert_eq!((info["phase"].clone(), info["encrypted"].clone()), (json!("running"), json!(false)));
    assert_eq!(app.call("networks", json!({})), json!([]));
    // Nothing to remove, and biometrics have no key to wrap.
    assert_eq!(app.err_with("remove_passcode", PASSCODE.as_bytes())["kind"], "invalid");
    app.call("set_biometric_availability", json!({"available": true}));
    assert_eq!(app.err("set_biometric", json!({"enabled": true}))["kind"], "invalid");
    assert_eq!(app.call("app_info", json!({}))["biometric_unlock"], false);

    // Locking stops the core; the dir shows as locked but opens again without a passcode.
    let info = app.call("lock", json!({}));
    assert_eq!((info["phase"].clone(), info["encrypted"].clone()), (json!("locked"), json!(false)));
    assert_eq!(app.err("networks", json!({}))["kind"], "locked");
    app.err_with("unlock", PASSCODE.as_bytes());
    assert_eq!(app.call("open_plain", json!({}))["phase"], "running");

    // A passcode added later encrypts in place; from then on `open_plain` is refused.
    assert_eq!(app.err_with("add_passcode", "short".as_bytes())["kind"], "invalid");
    let info = app.call_with("add_passcode", PASSCODE.as_bytes());
    assert_eq!((info["phase"].clone(), info["encrypted"].clone()), (json!("running"), json!(true)));
    assert_eq!(app.err_with("add_passcode", PASSCODE.as_bytes())["kind"], "invalid");
    assert_eq!(app.call("lock", json!({}))["encrypted"], true);
    assert_eq!(app.err("open_plain", json!({}))["kind"], "invalid");
    assert_eq!(app.call_with("unlock", PASSCODE.as_bytes())["phase"], "running");

    // Removing it needs it, and drops the biometric wrapping with it.
    let (ok, _) = app.raw("enable_biometric_key", json!({}), &[]);
    assert!(ok);
    assert_eq!(app.call("app_info", json!({}))["biometric_unlock"], true);
    assert_eq!(app.err_with("remove_passcode", "wrong passcode".as_bytes())["kind"], "wrong_passcode");
    let info = app.call_with("remove_passcode", PASSCODE.as_bytes());
    assert_eq!((info["encrypted"].clone(), info["biometric_unlock"].clone()), (json!(false), json!(false)));
    assert_eq!(app.call("networks", json!({})), json!([]));

    // Erasing a dir without a passcode needs none.
    assert_eq!(app.call_with("erase_all", &[])["phase"], "setup");
}

/// Passcodes and the biometric wrapping key cross the bridge as the call's body (bytes the
/// app wipes), never inside JSON arguments, which the apps can only build as immutable
/// strings (#20). The old JSON forms are refused, so nothing sends a secret that way by
/// mistake.
#[test]
fn secrets_cross_the_bridge_as_bytes_only() {
    let app = App::new();
    assert_eq!(app.err("setup", json!({"passcode": PASSCODE}))["kind"], "invalid");
    assert_eq!(app.err_with("setup", &[0xff, 0xfe, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46])["kind"], "invalid", "not UTF-8");
    assert_eq!(app.call_with("setup", PASSCODE.as_bytes())["phase"], "running");

    // change_passcode: old ‖ 0 ‖ new.
    let new = "orca pod at lime kiln";
    let mut body = PASSCODE.as_bytes().to_vec();
    body.push(0);
    body.extend_from_slice(new.as_bytes());
    assert_eq!(app.err("change_passcode", json!({"old": PASSCODE, "new": new}))["kind"], "invalid");
    assert_eq!(app.err_with("change_passcode", PASSCODE.as_bytes())["kind"], "invalid", "no separator");
    let mut wrong = b"not the passcode".to_vec();
    wrong.push(0);
    wrong.extend_from_slice(new.as_bytes());
    assert_eq!(app.err_with("change_passcode", &wrong)["kind"], "wrong_passcode");
    app.call_with("change_passcode", &body);
    app.call("lock", json!({}));
    assert_eq!(app.err("unlock", json!({"passcode": new}))["kind"], "invalid");
    assert_eq!(app.err_with("unlock", PASSCODE.as_bytes())["kind"], "wrong_passcode");
    assert_eq!(app.call_with("unlock", new.as_bytes())["phase"], "running");
    assert_eq!(app.err("unlock_biometric", json!({"kek": "AAAA"}))["kind"], "invalid");
    assert_eq!(app.err("erase_all", json!({"passcode": new}))["kind"], "invalid");
    assert_eq!(app.call_with("erase_all", new.as_bytes())["phase"], "setup");
}

/// The body is taken, not copied: the passcode strings own the call's buffer, so wiping
/// them on drop wipes every byte the app sent.
#[test]
fn passcode_bodies_are_moved_not_copied() {
    let mut body = zeroize::Zeroizing::new(b"old passcode\0new passcode".to_vec());
    let ptr = body.as_ptr();
    let (old, new) = dispatch::two_passcodes(&mut body).unwrap();
    assert_eq!((old.as_str(), new.as_str()), ("old passcode", "new passcode"));
    assert!(body.is_empty() && body.capacity() == 0, "nothing left behind in the call's buffer");
    assert_eq!(old.as_ptr(), ptr, "the old passcode is the call's buffer itself");
    let p = dispatch::passcode(b"salish".to_vec()).unwrap();
    assert_eq!(p.as_str(), "salish");
    assert!(dispatch::passcode(vec![0xff]).is_err());
}

#[test]
fn nothing_private_is_written_in_plaintext() {
    let app = App::new();
    app.call_with("setup", PASSCODE.as_bytes());
    let link = start_server();
    app.call("create_network", json!({"link": link, "name": "plaintextcanary", "nick": "canarynick"}));
    app.call("lock", json!({}));
    let mut stack = vec![app._dir.path().join("data")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let bytes = std::fs::read(&p).unwrap();
            for needle in ["plaintextcanary", "canarynick"] {
                assert!(
                    !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
                    "{} contains {needle}",
                    p.display()
                );
            }
        }
    }
}

#[test]
fn two_apps_talk_through_a_real_server() {
    let link = start_server();
    let tahlequah = App::new();
    let blackberry = App::new();
    tahlequah.call_with("setup", PASSCODE.as_bytes());
    blackberry.call_with("setup", PASSCODE.as_bytes());

    let net = tahlequah.call("create_network", json!({"link": link, "name": "jpod", "nick": "tahlequah"}));
    let net = net.as_str().unwrap().to_string();
    let chan = tahlequah.call("create_channel", json!({"network": net, "name": "#general", "closed": false}));
    assert_eq!(chan["kind"], "channel");

    let invite = tahlequah.call("create_invite", json!({"network": net, "note": "for blackberry"}));
    let invite = invite.as_str().unwrap();
    assert!(invite.starts_with("rainshadow://"));
    // Pasted with junk around it, the way phones mangle links.
    blackberry.call("join_network", json!({"link": format!("  {invite}\n"), "nick": "blackberry"}));
    blackberry.wait_event("network_joined", |e| e["type"] == "network_joined");
    let bb_net = blackberry.call("networks", json!({}))[0]["id"].as_str().unwrap().to_string();
    let bb_chan = blackberry.call("join_channel", json!({"network": bb_net, "name": "#general"}));

    let id = blackberry.call("send", json!({"buffer": bb_chan, "text": "hello from **blackberry**"}));
    assert_eq!(id.as_str().unwrap().len(), 64);
    tahlequah.wait_event("line from blackberry", |e| e["type"] == "line" && e["line"]["text"] == "hello from **blackberry**");

    let page = tahlequah.call("history_before", json!({"buffer": chan, "limit": 50}));
    assert!(page["lines"].as_array().unwrap().iter().any(|l| l["nick"] == "blackberry"));

    // A file: bytes in as the body, bytes out from fetch_file; a PNG previews, text doesn't.
    let png: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R'];
    let (ok, fid) = tahlequah.raw("send_file", json!({"buffer": chan, "name": "dot.png", "caption": "a dot"}), png);
    assert!(ok, "{}", String::from_utf8_lossy(&fid));
    let fid: String = serde_json::from_slice(&fid).unwrap();
    blackberry.wait_event("file line", |e| e["type"] == "line" && e["line"]["file"]["name"] == "dot.png");
    let (ok, bytes) = blackberry.raw("fetch_file", json!({"buffer": bb_chan, "id": fid}), &[]);
    assert!(ok);
    assert_eq!(bytes, png);
    let (ok, tid) = tahlequah.raw("send_file", json!({"buffer": chan, "name": "a.txt", "caption": ""}), b"plain text");
    assert!(ok);
    let tid: String = serde_json::from_slice(&tid).unwrap();
    assert_eq!(tahlequah.err("file_preview", json!({"buffer": chan, "id": tid}))["kind"], "not_image");
}

/// A PNG header declaring `w` × `h` (nothing decodable follows).
fn png_header(w: u32, h: u32) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    b.extend_from_slice(&w.to_be_bytes());
    b.extend_from_slice(&h.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0]);
    b
}

/// `file_preview` hands the app only images it can afford to decode: a 20000 × 20000 PNG is
/// a few bytes on the wire and 1.6 GB as pixels, which killed the iOS app every time its
/// line scrolled into view. The core reads the size from the header and refuses it for every
/// client (`not_image`: the line shows a file card); a plausible size still previews.
#[test]
fn file_preview_refuses_huge_dimensions() {
    let app = App::new();
    app.call_with("setup", PASSCODE.as_bytes());
    let link = start_server();
    let net = app.call("create_network", json!({"link": link, "name": "jpod", "nick": "tahlequah"}));
    let chan = app.call("create_channel", json!({"network": net, "name": "#general", "closed": false}));
    let send = |name: &str, bytes: &[u8]| -> String {
        let (ok, id) = app.raw("send_file", json!({"buffer": chan, "name": name, "caption": ""}), bytes);
        assert!(ok, "{}", String::from_utf8_lossy(&id));
        serde_json::from_slice(&id).unwrap()
    };
    let huge = send("huge.png", &png_header(20_000, 20_000));
    let tall = send("tall.png", &png_header(1, 8193));
    let fine = send("fine.png", &png_header(8192, 8192));
    let headless = send("cut.png", b"\x89PNG\r\n\x1a\n");
    for id in [&huge, &tall, &headless] {
        assert_eq!(app.err("file_preview", json!({"buffer": chan, "id": id}))["kind"], "not_image");
    }
    let (ok, bytes) = app.raw("file_preview", json!({"buffer": chan, "id": fine}), &[]);
    assert!(ok, "{}", String::from_utf8_lossy(&bytes));
    assert_eq!(bytes, png_header(8192, 8192));
    // The file itself is still there to save.
    let (ok, bytes) = app.raw("fetch_file", json!({"buffer": chan, "id": huge}), &[]);
    assert!(ok);
    assert_eq!(bytes, png_header(20_000, 20_000));
}

/// `enable_biometric_key` writes the vault's biometric wrapping and then hands the app the
/// key to seal. Before the fix the call was abortable: a `lock` landing between the two left
/// a wrapping nobody could open, and the lock screen offered biometrics that always failed
/// over to the passcode. Now the call runs to completion, so the vault has the wrapping
/// exactly when the app got the key.
#[test]
fn enable_biometric_key_not_aborted_by_lock() {
    assert!(!abortable("enable_biometric_key"));
    assert!(!abortable("set_biometric"));
    assert!(abortable("networks"), "ordinary calls are still dropped by a lock");
    let _host = BIOMETRIC_HOST.lock().unwrap_or_else(|e| e.into_inner());
    let app = Arc::new(App::new());
    app.call_with("setup", PASSCODE.as_bytes());
    app.call("set_biometric_availability", json!({"available": true}));
    for round in 0..8 {
        let a = app.clone();
        let enabling = std::thread::spawn(move || a.raw("enable_biometric_key", json!({}), &[]));
        if round % 2 == 1 {
            std::thread::yield_now();
        }
        app.call("lock", json!({}));
        let (ok, body) = enabling.join().unwrap();
        // Whatever the timing, the vault and the answer agree: a key was handed out if and
        // only if the vault has a wrapping for it, and that key opens it.
        let info = app.call_with("unlock", PASSCODE.as_bytes());
        assert_eq!(info["biometric_unlock"].as_bool().unwrap(), ok, "round {round}: {}", String::from_utf8_lossy(&body));
        if ok {
            assert!(body.len() > 32);
            app.call("lock", json!({}));
            assert_eq!(app.call_with("unlock_biometric", &body[..32])["phase"], "running");
            app.call("set_biometric", json!({"enabled": false}));
        } else {
            let e: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(e["kind"], "locked", "refused only because the lock came first");
        }
        assert_eq!(app.call("app_info", json!({}))["biometric_unlock"], false);
    }
    // Back to the process default (the lifecycle test expects biometrics to be unavailable
    // until it says otherwise).
    app.call("set_biometric_availability", json!({"available": false, "reason": "no sensor"}));
}

#[test]
fn concurrent_calls_all_answer() {
    let app = App::new();
    app.call_with("setup", PASSCODE.as_bytes());
    let app = Arc::new(app);
    let threads: Vec<_> = (0..16)
        .map(|i| {
            let a = app.clone();
            std::thread::spawn(move || {
                let m = if i % 2 == 0 { "buffers" } else { "networks" };
                a.call(m, json!({}));
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
}

#[test]
fn a_lock_during_unlock_wins() {
    let app = Arc::new(App::new());
    app.call_with("setup", PASSCODE.as_bytes());
    app.call("lock", json!({}));
    // Lock once Argon2id is done but before the core starts, as when the app is
    // backgrounded right after the passcode was submitted. (A sleep instead of the pause
    // raced: the lock could land before the unlock began, or after it finished.)
    let (reached_tx, reached) = tokio::sync::oneshot::channel();
    let (go, go_rx) = tokio::sync::oneshot::channel();
    let state = unsafe { &(*app.h).state };
    *state.unlock_pause.lock().unwrap() = Some((reached_tx, go_rx));
    let a = app.clone();
    let unlocking = std::thread::spawn(move || a.raw("unlock", json!({}), PASSCODE.as_bytes()));
    reached.blocking_recv().unwrap();
    app.call("lock", json!({}));
    go.send(()).unwrap();
    let (ok, body) = unlocking.join().unwrap();
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert!(!ok, "unlock should have been refused, got {v}");
    assert_eq!(v["kind"], "locked");
    assert_eq!(app.call("app_info", json!({}))["phase"], "locked");
    assert_eq!(app.err("networks", json!({}))["kind"], "locked");
}

#[test]
fn wrong_passcodes_back_off() {
    let app = App::new();
    app.call_with("setup", PASSCODE.as_bytes());
    app.call("lock", json!({}));
    for _ in 0..3 {
        assert_eq!(app.err_with("unlock", "wrong passcode".as_bytes())["kind"], "wrong_passcode");
    }
    // Even the right one waits now.
    assert_eq!(app.err_with("unlock", PASSCODE.as_bytes())["kind"], "wait");
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(app.call_with("unlock", PASSCODE.as_bytes())["phase"], "running");
}

#[test]
fn push_settings_through_the_c_abi() {
    use rainshadow_proto::{b64, wake};
    let app = App::new();
    // The allowlist can be set before setup/unlock.
    app.call("set_push_relays", json!({"relays": ["https://push.test"]}));
    app.call_with("setup", PASSCODE.as_bytes());
    let link = start_server();
    app.call("create_network", json!({"link": link, "name": "jpod", "nick": "tahlequah"}));
    assert_eq!(app.call("push_settings", json!({}))["enabled"], false);

    let relay = wake::KeyPair::generate();
    let settings = json!({
        "relayUrl": "https://push.test", "relayKeyId": 0,
        "relayPublicKey": b64::encode(&relay.public_key()),
        "apnsToken": "0a".repeat(32), "apnsEnv": "sandbox", "tier": "full", "level": "direct",
    });
    assert_eq!(app.err("set_push", json!({"settings": {"relayUrl": "x"}}))["kind"], "invalid");
    app.call("set_push", json!({"settings": settings}));
    app.wait_event("push_keys_changed", |e| e["type"] == "push_keys_changed");
    let s = app.call("push_settings", json!({}));
    assert_eq!(s["enabled"], true);
    assert_eq!(s["tier"], "full");
    assert_eq!(s["level"], "direct");
    assert!(s.get("apns_token").is_none(), "settings never echo the token");
    let keys = app.call("push_notify_keys", json!({}));
    assert_eq!(keys.as_array().unwrap().len(), 1, "one group: the network");

    // The extension's entry point opens a preview sealed to that key, for that cap.
    let seed: [u8; 32] = b64::decode_array(keys[0]["seed"].as_str().unwrap()).unwrap();
    let cap = b64::decode(keys[0]["cap"].as_str().unwrap()).unwrap();
    assert!(cap.len() > wake::ENC_LEN, "the published cap itself");
    let sealed = wake::seal_preview(
        &wake::KeyPair::from_seed(seed).public_key(),
        &cap,
        &wake::Preview {
            network: "jpod".into(),
            channel: None,
            sender: "blackberry".into(),
            text: Some("hi".into()),
            invite: false,
            ts_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64,
        },
    )
    .unwrap();
    // The keychain item goes over exactly as `push_notify_keys` returned it.
    let (ok, raw_keys) = app.raw("push_notify_keys", json!({}), &[]);
    assert!(ok);
    let preview = b64::encode(&sealed);
    let (tx, rx) = mpsc::channel::<Reply>();
    let ctx = Box::into_raw(Box::new(tx)) as *mut c_void;
    let (_, raw_rosters) = app.raw("push_rosters", json!({}), &[]);
    unsafe {
        rs_open_preview(
            raw_keys.as_ptr(),
            raw_keys.len(),
            raw_rosters.as_ptr(),
            raw_rosters.len(),
            preview.as_ptr(),
            preview.len(),
            on_done,
            ctx,
        )
    };
    let (ok, bytes) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    // Nobody else is in the network, so its roster is empty and no preview checks out:
    // an unsigned one naming "blackberry" gets the generic text (#16).
    assert!(!ok);
    let e: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(e["kind"], "unverified");
    let rosters = app.call("push_rosters", json!({}));
    assert_eq!(rosters.as_array().unwrap().len(), 1);
    assert_eq!(rosters[0]["cap_ref"], b64::encode(&wake::cap_ref(&cap)));
    assert_eq!(rosters[0]["network"], "jpod");
    assert_eq!(rosters[0]["members"], json!([]));

    app.call("set_push", json!({"settings": null}));
    assert_eq!(app.call("push_settings", json!({}))["enabled"], false);
    assert_eq!(app.call("push_notify_keys", json!({})), json!([]));
}

/// A call takes its cancellation token before it can touch the `Client`. If a `lock` runs to
/// completion before the call gets going (it was spawned, but the runtime scheduled the lock
/// first), the call must still be cancelled instead of running with the data key alive
/// while the UI says locked. Before the fix, such a call registered its abort handle after
/// `lock` had drained the in-flight list and ran to the end.
#[tokio::test]
async fn lock_aborts_call_registered_late() {
    let dir = tempfile::tempdir().unwrap();
    let st = State::new(dir.path().join("data"), 1000, Arc::new(|_: &[u8]| {}));
    let token = st.cancel_token();
    assert!(st.lock().await, "nothing holds the data dir");
    let started = Instant::now();
    let r: Result<u8, _> = st
        .guarded(token, async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(7)
        })
        .await;
    assert_eq!(r.unwrap_err().kind, "locked");
    assert!(started.elapsed() < Duration::from_secs(5), "cancelled at once, not run");
    // A call started after the lock runs under a fresh token.
    let r: Result<u8, _> = st.guarded(st.cancel_token(), async { Ok(8) }).await;
    assert_eq!(r.unwrap(), 8);
}
