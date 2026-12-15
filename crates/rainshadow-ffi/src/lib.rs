//! rainshadow-ffi: the C ABI the iOS app (SwiftUI) uses to run `rainshadow-core` in-process,
//! and the same calls over JNI for the Android app (jni.rs).
//!
//! Same contract as the desktop's Tauri bridge (GUI.md §7), over plain C: keys, MLS state and
//! passcodes stay in Rust; Swift gets display DTOs (`rainshadow-dto`) as JSON, and file bytes.
//! The header is `include/rainshadow_ffi.h`.
//!
//! * [`rs_init`] once at launch: the data dir and an event callback. Returns a handle that
//!   lives for the rest of the process.
//! * [`rs_call`]: `method` + JSON args (+ a byte body for `send_file`). The completion is
//!   called exactly once, on a Rust worker thread, with `ok` and either the JSON result
//!   (or raw bytes for `file_preview` / `fetch_file`, and for `enable_biometric_key`: the
//!   32-byte wrapping key followed by JSON, see dispatch.rs) or an `ErrorDto` JSON.
//! * Events arrive on the event callback, also on a worker thread: `EventDto` JSON.
//!
//! Buffers handed to callbacks are only valid during the call; Swift copies them.

mod dispatch;
#[cfg(target_os = "android")]
mod jni;
mod keychain;
mod push;
mod state;

use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use rainshadow_dto::ErrorDto;

pub use state::{AppInfo, State};

/// `(ctx, ok, data, len)`. `data` is valid only during the call.
pub type RsCallback = extern "C" fn(ctx: *mut c_void, ok: bool, data: *const u8, len: usize);

/// An opaque pointer Swift gave us, handed back to its callback. Swift's side is
/// thread-safe (it hops to the main actor), so moving it across threads is fine.
#[derive(Clone, Copy)]
struct Ctx(*mut c_void);
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}

/// `RsHandle` in the C header.
pub struct Handle {
    state: Arc<State>,
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rainshadow")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

/// Start the bridge. `data_dir`: UTF-8 path of the app's data dir (created if missing).
/// `on_event` gets every core event as `EventDto` JSON (`ok` is always true).
/// Returns null if `data_dir` isn't valid UTF-8. Call once; the handle is never freed.
///
/// # Safety
/// `data_dir` must be a NUL-terminated string. `on_event` must be callable from any thread
/// for the life of the process, with `ctx`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rs_init(
    data_dir: *const c_char,
    poll_ms: u64,
    on_event: RsCallback,
    ctx: *mut c_void,
) -> *const Handle {
    if data_dir.is_null() {
        return std::ptr::null();
    }
    let Ok(dir) = unsafe { CStr::from_ptr(data_dir) }.to_str() else {
        return std::ptr::null();
    };
    let ctx = Ctx(ctx);
    let sink: state::EventSink = Arc::new(move |json: &[u8]| {
        let c = ctx;
        on_event(c.0, true, json.as_ptr(), json.len());
    });
    let h = Box::new(Handle { state: Arc::new(State::new(PathBuf::from(dir), poll_ms, sink)) });
    Box::into_raw(h)
}

/// Call `method` with JSON `args` (may be empty = `{}`) and an optional byte `body`.
/// `done(ctx, ok, data, len)` is called exactly once, from a worker thread.
///
/// # Safety
/// `h` must come from [`rs_init`]. `method` must be NUL-terminated; `args`/`body` must
/// point to `args_len`/`body_len` readable bytes (or be null with length 0). They're copied
/// before this returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rs_call(
    h: *const Handle,
    method: *const c_char,
    args: *const u8,
    args_len: usize,
    body: *const u8,
    body_len: usize,
    done: RsCallback,
    ctx: *mut c_void,
) {
    let ctx = Ctx(ctx);
    let fail = move |e: ErrorDto| {
        let json = serde_json::to_vec(&e).unwrap_or_default();
        let c = ctx;
        done(c.0, false, json.as_ptr(), json.len());
    };
    if h.is_null() || method.is_null() {
        return fail(ErrorDto::invalid("rs_call: null handle or method"));
    }
    let state = unsafe { &*h }.state.clone();
    let Ok(method) = unsafe { CStr::from_ptr(method) }.to_str().map(str::to_owned) else {
        return fail(ErrorDto::invalid("rs_call: method isn't UTF-8"));
    };
    let copy = |p: *const u8, n: usize| -> Vec<u8> {
        if p.is_null() || n == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(p, n) }.to_vec() }
    };
    // The body can hold a passcode or a wrapping key: wiped once the call is over (as are
    // the args, which shouldn't hold one any more).
    let args = zeroize::Zeroizing::new(copy(args, args_len));
    let body = zeroize::Zeroizing::new(copy(body, body_len));
    spawn_call(state, method, args, body, move |ok, data| {
        let c = ctx;
        done(c.0, ok, data.as_ptr(), data.len());
    });
}

/// Whether a `lock` that finds `method` still running drops it where it stands. Lifecycle
/// calls and the two that rewrite the whole data dir (`add_passcode`, `remove_passcode`) run
/// to completion; so do the two that change the vault's biometric wrapping, since
/// the app seals (or forgets) its copy of the wrapping key only on their answer: an
/// `enable_biometric_key` cut off between writing the vault and answering would leave a
/// wrapping nobody can open, and the lock screen offering biometrics that always fail.
/// Everything else holds a `Client` and is aborted.
pub(crate) fn abortable(method: &str) -> bool {
    !matches!(
        method,
        "lock"
            | "erase_all"
            | "app_info"
            | "setup"
            | "unlock"
            | "open_plain"
            | "add_passcode"
            | "remove_passcode"
            | "unlock_biometric"
            | "set_biometric_availability"
            | "enable_biometric_key"
            | "set_biometric"
    )
}

/// Run one call on the runtime; `done(ok, data)` is called exactly once, on a worker
/// thread. Shared by the C ABI and the JNI entry points (jni.rs).
pub(crate) fn spawn_call(
    state: Arc<State>,
    method: String,
    args: zeroize::Zeroizing<Vec<u8>>,
    body: zeroize::Zeroizing<Vec<u8>>,
    done: impl FnOnce(bool, &[u8]) + Send + 'static,
) {
    let rt = runtime();
    // Taken before the call can touch the `Client`, so a `lock` from here on cancels it.
    let token = abortable(&method).then(|| state.cancel_token());
    rt.spawn(async move {
        // The inner task may panic; the outer one still answers, so the caller's
        // continuation always resumes.
        let inner = tokio::spawn(async move {
            let call = dispatch::call(&state, &method, &args, body);
            match token {
                Some(t) => state.guarded(t, call).await,
                None => call.await,
            }
        });
        let result = inner.await;
        let fail = |e: ErrorDto| serde_json::to_vec(&e).unwrap_or_default();
        match result {
            Ok(Ok(dispatch::Out::Json(v))) => {
                let json = serde_json::to_vec(&v).unwrap_or_else(|_| b"null".to_vec());
                done(true, &json);
            }
            Ok(Ok(dispatch::Out::Bytes(b))) => done(true, &b),
            // Wiped when `b` drops, right after the app has copied it.
            Ok(Ok(dispatch::Out::Secret(b))) => done(true, &b[..]),
            Ok(Err(e)) => done(false, &fail(e)),
            Err(e) => done(false, &fail(ErrorDto { kind: "internal".into(), message: format!("rainshadow failed: {e}") })),
        }
    });
}

/// For the Notification Service Extension, which has no core: open a sealed preview with
/// the notify keys the app left in the shared keychain, and check its signature against
/// the roster of the cap it was sealed for (SPEC §8.9). `keys` is the keychain item's bytes
/// as `push_notify_keys` returned them (a JSON array of `{cap, seed}`), handed over
/// undecoded; `rosters` is the item stored from `push_rosters`; `preview` is the push's `p`
/// (base64url). `done` is called once, before this returns, with the preview JSON
/// (`network`, `channel`, `sender`, `text`, `invite`; names from the roster) or an
/// `ErrorDto` (`no_key` when no seed opens it, `unverified` when no device in the roster
/// signed it, `stale`). The caller wipes `keys` afterwards.
///
/// # Safety
/// `keys` / `rosters` / `preview` must point to `keys_len` / `rosters_len` / `preview_len`
/// readable bytes (or be null with length 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rs_open_preview(
    keys: *const u8,
    keys_len: usize,
    rosters: *const u8,
    rosters_len: usize,
    preview: *const u8,
    preview_len: usize,
    done: RsCallback,
    ctx: *mut c_void,
) {
    let slice = |p: *const u8, n: usize| -> &[u8] {
        if p.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n) } }
    };
    // Read in place: no copy of the keys is made on this side.
    let (ok, json) = match push::open_preview(
        slice(keys, keys_len),
        slice(rosters, rosters_len),
        slice(preview, preview_len),
    ) {
        Ok(p) => (true, serde_json::to_vec(&p).unwrap_or_default()),
        Err(e) => (false, serde_json::to_vec(&e).unwrap_or_default()),
    };
    done(ctx, ok, json.as_ptr(), json.len());
}

#[cfg(test)]
mod tests;
