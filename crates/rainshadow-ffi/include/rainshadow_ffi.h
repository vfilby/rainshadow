// C ABI of rainshadow-ffi (crates/rainshadow-ffi/src/lib.rs), used by the iOS app. Hand-written;
// keep in sync. The Android app calls the same dispatch over JNI (src/jni.rs).
//
// One handle per process. Every rs_call answers exactly once, on a Rust worker thread:
// ok = true with the JSON result (or raw bytes for file_preview / fetch_file, and for
// enable_biometric_key: the 32-byte key, then JSON; Android only), or
// ok = false with an ErrorDto JSON ({"kind": ..., "message": ...}). Buffers passed to
// callbacks are valid only during the callback.

#ifndef RAINSHADOW_FFI_H
#define RAINSHADOW_FFI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RsHandle RsHandle;

typedef void (*RsCallback)(void *ctx, bool ok, const uint8_t *data, size_t len);

/// Start the bridge on `data_dir` (UTF-8, created if missing). `on_event` gets every core
/// event (EventDto JSON) with `ctx`, from any thread, for the life of the process.
/// NULL if `data_dir` isn't valid UTF-8.
const RsHandle *rs_init(const char *data_dir, uint64_t poll_ms, RsCallback on_event, void *ctx);

/// Call `method` with JSON `args` (may be empty) and an optional byte `body`: the file for
/// send_file; the passcode (UTF-8) for setup, unlock and erase_all; old passcode, a 0 byte,
/// new passcode for change_passcode. Secrets never go in `args`. Inputs are copied before
/// this returns, and Rust wipes its copy of `body`; the caller wipes its own.
void rs_call(const RsHandle *h, const char *method,
             const uint8_t *args, size_t args_len,
             const uint8_t *body, size_t body_len,
             RsCallback done, void *ctx);

/// For the Notification Service Extension (no handle needed): open a sealed preview and
/// check its signature. `keys` = the shared keychain item as push_notify_keys returned it
/// (a JSON array of {"cap", "seed"}, base64url), undecoded; `rosters` = the item stored
/// from push_rosters; `preview` = the push's "p" (base64url). `done` is called once, before
/// this returns: ok = true with {"network", "channel", "sender", "text", "invite"}, names
/// from the roster; or ok = false with an ErrorDto (kind "no_key" when no seed opens it,
/// "unverified" when no device in the cap's roster signed it, "stale" when it is over an
/// hour old). Read in place, not copied; the caller wipes `keys` afterwards.
void rs_open_preview(const uint8_t *keys, size_t keys_len,
                     const uint8_t *rosters, size_t rosters_len,
                     const uint8_t *preview, size_t preview_len,
                     RsCallback done, void *ctx);

#ifdef __cplusplus
}
#endif

#endif
