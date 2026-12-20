//! The same bridge for the Android app, over JNI: `com.eff3.rainshadow.core.Native`
//! (apps/rainshadow-android). Same contract as `rs_init` / `rs_call`: JSON args in, the
//! JSON result (or bytes) or an `ErrorDto` out, exactly once per call, from a Rust worker
//! thread. Kotlin's `Native.Callback.onResult(ok, data)` gets them; the byte array is its
//! own copy.
//!
//! One state per process, made by the first `init` (the app calls it once, from
//! `Application.onCreate`); later calls return the same one.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use jni::JNIEnv;
use jni::JavaVM;
use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jbyteArray, jlong};
use rainshadow_dto::ErrorDto;

use crate::state::{EventSink, State};

static STATE: OnceLock<Arc<State>> = OnceLock::new();

/// Call `target.onResult(ok, data)` from whatever thread this is (tokio workers are attached
/// once, as daemons, and stay attached).
fn deliver(vm: &JavaVM, target: &GlobalRef, ok: bool, data: &[u8]) {
    let Ok(mut env) = vm.attach_current_thread_as_daemon() else { return };
    let Ok(arr) = env.byte_array_from_slice(data) else {
        let _ = env.exception_clear();
        return;
    };
    let r = env.call_method(target, "onResult", "(Z[B)V", &[JValue::Bool(ok as jboolean), JValue::Object(&arr)]);
    if r.is_err() || env.exception_check().unwrap_or(false) {
        // A throwing callback is Kotlin's bug; don't let it unwind into Rust.
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    let _ = env.delete_local_ref(arr);
}

/// `Native.init(dataDir: String, pollMs: Long, events: Callback): Boolean`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_eff3_rainshadow_core_Native_init(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    poll_ms: jlong,
    events: JObject,
) -> jboolean {
    if STATE.get().is_some() {
        return 1;
    }
    let Ok(dir) = env.get_string(&data_dir).map(String::from) else { return 0 };
    let (Ok(vm), Ok(target)) = (env.get_java_vm(), env.new_global_ref(events)) else { return 0 };
    let vm = Arc::new(vm);
    let sink: EventSink = Arc::new(move |json: &[u8]| deliver(&vm, &target, true, json));
    let _ = STATE.set(Arc::new(State::new(PathBuf::from(dir), poll_ms.max(0) as u64, sink)));
    1
}

/// `Native.call(method: String, args: ByteArray?, body: ByteArray?, done: Callback)`.
/// The arrays are copied before this returns.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_eff3_rainshadow_core_Native_call(
    mut env: JNIEnv,
    _class: JClass,
    method: JString,
    args: JByteArray,
    body: JByteArray,
    done: JObject,
) {
    let (Ok(vm), Ok(target)) = (env.get_java_vm(), env.new_global_ref(done)) else { return };
    let fail = |vm: &JavaVM, e: ErrorDto| deliver(vm, &target, false, &serde_json::to_vec(&e).unwrap_or_default());
    let Some(state) = STATE.get().cloned() else {
        return fail(&vm, ErrorDto::invalid("Native.call before Native.init"));
    };
    let Ok(method) = env.get_string(&method).map(String::from) else {
        return fail(&vm, ErrorDto::invalid("Native.call: bad method"));
    };
    // A failed copy (an OutOfMemoryError on a large body) is an error, not an empty array:
    // an empty `send_file` body would publish an empty file under the user's name.
    let copy = |a: &JByteArray| -> Option<Vec<u8>> {
        if a.is_null() { Some(Vec::new()) } else { env.convert_byte_array(a).ok() }
    };
    // The body can hold a passcode or a wrapping key (Kotlin wipes its array after the
    // call): this copy is wiped once the call is over, like the args.
    let Some(args) = copy(&args).map(zeroize::Zeroizing::new) else {
        let _ = env.exception_clear();
        return fail(&vm, ErrorDto::invalid("Native.call: couldn't read args"));
    };
    let Some(body) = copy(&body).map(zeroize::Zeroizing::new) else {
        let _ = env.exception_clear();
        return fail(&vm, ErrorDto::invalid("Native.call: couldn't read body"));
    };
    crate::spawn_call(state, method, args, body, move |ok, data| deliver(&vm, &target, ok, data));
}

/// `Native.openPreview(keys: ByteArray, rosters: ByteArray, preview: ByteArray): ByteArray`.
/// The same as `rs_open_preview` (lib.rs): for the push handler, which runs while the app
/// is locked and has no core. `keys` is the stored `push_notify_keys` answer, `rosters` the
/// stored `push_rosters` answer, `preview` the push's `p`. Returns the preview JSON, or an
/// `ErrorDto` JSON prefixed with a 0 byte (`no_key`, `unverified`, `stale`). Synchronous;
/// the copies made here are wiped before it returns. Kotlin wipes its own `keys` after.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_eff3_rainshadow_core_Native_openPreview(
    mut env: JNIEnv,
    _class: JClass,
    keys: JByteArray,
    rosters: JByteArray,
    preview: JByteArray,
) -> jbyteArray {
    let copy = |env: &mut JNIEnv, a: &JByteArray| -> zeroize::Zeroizing<Vec<u8>> {
        zeroize::Zeroizing::new(if a.is_null() { Vec::new() } else { env.convert_byte_array(a).unwrap_or_default() })
    };
    let keys = copy(&mut env, &keys);
    let rosters = copy(&mut env, &rosters);
    let preview = copy(&mut env, &preview);
    let out = match crate::push::open_preview(&keys, &rosters, &preview) {
        Ok(p) => serde_json::to_vec(&p).unwrap_or_default(),
        Err(e) => {
            let mut v = vec![0u8];
            v.extend(serde_json::to_vec(&e).unwrap_or_default());
            v
        }
    };
    match env.byte_array_from_slice(&out) {
        Ok(arr) => arr.into_raw(),
        Err(_) => {
            let _ = env.exception_clear();
            std::ptr::null_mut()
        }
    }
}
