//! "Unlock with Face ID / Touch ID" on iOS (SPEC §9.1): a random 32-byte wrapping key in the
//! Keychain, readable only after biometry with the faces/fingers enrolled when it was stored
//! (`kSecAccessControlBiometryCurrentSet`), on this device only, only while the device has a
//! passcode. Core keeps the data key wrapped under it in `vault.json`; the passcode always
//! works too. Same scheme as the desktop's `keychain.rs`; the key never leaves Rust.
//!
//! Reading the item shows the system Face ID prompt and blocks: call it off the main thread
//! (the FFI runs it on a blocking tokio thread).
//!
//! Android works differently (`imp` for Android below): the app holds the sealed key.

use zeroize::Zeroizing;

/// Whether biometric unlock can be set up here; `Err` says why not (display-ready).
pub type Availability = Result<(), String>;

#[cfg(target_os = "ios")]
mod imp {
    use rainshadow_core::atrest::KEYCHAIN_SERVICE;
    use security_framework::access_control::{ProtectionMode, SecAccessControl};
    use security_framework::passwords::{
        AccessControlOptions, PasswordOptions, delete_generic_password_options, generic_password,
        set_generic_password_options,
    };
    use zeroize::Zeroizing;

    const MISSING_ENTITLEMENT: i32 = -34018;
    const NOT_FOUND: i32 = -25300;
    const USER_CANCELED: i32 = -128;
    const AUTH_FAILED: i32 = -25293;
    /// errSecNotAvailable / no passcode or no enrolled biometry.
    const NOT_AVAILABLE: i32 = -25291;

    fn opts(account: &str) -> PasswordOptions {
        let mut o = PasswordOptions::new_generic_password(KEYCHAIN_SERVICE, account);
        o.use_protected_keychain();
        o
    }

    fn describe(e: security_framework::base::Error) -> String {
        match e.code() {
            MISSING_ENTITLEMENT => "this build can't use the Keychain; use the passcode".into(),
            USER_CANCELED => "Face ID was cancelled".into(),
            AUTH_FAILED => "Face ID didn't match, or isn't set up on this device".into(),
            NOT_AVAILABLE => "set up Face ID (and a device passcode) in iOS Settings first".into(),
            c => format!("Keychain error {c}: {e}"),
        }
    }

    pub fn store(account: &str, key: &[u8; 32]) -> Result<(), String> {
        let ac = SecAccessControl::create_with_protection(
            Some(ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly),
            AccessControlOptions::BIOMETRY_CURRENT_SET.bits(),
        )
        .map_err(describe)?;
        let mut o = opts(account);
        o.set_access_control(ac);
        o.set_access_synchronized(Some(false));
        o.set_label("rainshadow data key (Face ID unlock)");
        set_generic_password_options(key, o).map_err(describe)
    }

    /// Shows the Face ID prompt. `Ok(None)` if the item is gone (e.g. enrolment changed).
    pub fn load(account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        match generic_password(opts(account)) {
            Ok(v) => Ok(Some(Zeroizing::new(v))),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(describe(e)),
        }
    }

    pub fn delete(account: &str) {
        let _ = delete_generic_password_options(opts(account));
    }

    /// Storing needs no biometric prompt, so a throwaway item tells whether it works here.
    pub fn probe() -> super::Availability {
        let account = format!("probe-{}", std::process::id());
        let r = store(&account, &[0u8; 32]);
        delete(&account);
        r
    }
}

/// Android (and any other non-iOS build, so host tests cover it): no keychain Rust can reach. The wrapping key goes to the app once, when
/// biometric unlock is turned on (`State::enable_biometric_key`); the app seals it with an
/// Android Keystore key that needs a strong biometric and is invalidated by new enrolments,
/// and hands it back to `unlock_biometric`. Whether the device can do that is the app's to
/// say (`set_biometric_availability`), so `store`/`load` here are never used.
#[cfg(not(target_os = "ios"))]
mod imp {
    use std::sync::Mutex;

    use zeroize::Zeroizing;

    pub static HOST: Mutex<Option<super::Availability>> = Mutex::new(None);

    const APP: &str = "the app keeps the key on Android";

    pub fn store(_account: &str, _key: &[u8; 32]) -> Result<(), String> {
        Err(APP.into())
    }
    pub fn load(_account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        Err(APP.into())
    }
    pub fn delete(_account: &str) {}
}

/// Probed once per process (the answer doesn't change while running, except for enrolment,
/// which only matters when storing; `store` reports that itself).
#[cfg(target_os = "ios")]
pub fn availability() -> Availability {
    static A: std::sync::OnceLock<Availability> = std::sync::OnceLock::new();
    A.get_or_init(imp::probe).clone()
}

/// Android: what the app said with `set_biometric_availability` (not yet: unavailable).
#[cfg(not(target_os = "ios"))]
pub fn availability() -> Availability {
    imp::HOST
        .lock()
        .expect("availability lock")
        .clone()
        .unwrap_or_else(|| Err("checking for fingerprint or face unlock".into()))
}

/// Android: the app's answer to "can this device do strong biometric unlock?". Ignored on
/// iOS (the Keychain answers there).
pub fn set_host_availability(a: Availability) {
    #[cfg(not(target_os = "ios"))]
    {
        *imp::HOST.lock().expect("availability lock") = Some(a);
    }
    #[cfg(target_os = "ios")]
    let _ = a;
}

pub fn store(account: &str, key: &[u8; 32]) -> Result<(), String> {
    imp::store(account, key)
}

/// The wrapping key as the fixed-size array core wants. `Ok(None)`: the item is gone.
pub fn load(account: &str) -> Result<Option<Zeroizing<[u8; 32]>>, String> {
    let Some(v) = imp::load(account)? else { return Ok(None) };
    if v.len() != 32 {
        return Ok(None);
    }
    let mut k = Zeroizing::new([0u8; 32]);
    k.copy_from_slice(&v);
    Ok(Some(k))
}

pub fn delete(account: &str) {
    imp::delete(account)
}
