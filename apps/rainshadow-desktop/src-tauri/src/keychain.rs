//! "Unlock with Touch ID" (SPEC §9.1): a random 32-byte wrapping key in the macOS
//! data-protection Keychain, readable only after Touch ID with the fingers enrolled when it
//! was stored (`kSecAccessControlBiometryCurrentSet`, this device only, only while the Mac
//! has a login password). Core keeps the data key wrapped under it in `vault.json`; the
//! passcode always works too.
//!
//! The data-protection Keychain needs the app to be code-signed with a keychain access group
//! (a provisioning profile with the app ID; see the app README). Unsigned and ad-hoc dev
//! builds get `errSecMissingEntitlement` (-34018), which [`probe`] turns into "not available
//! in this build", so Settings hides the option and says why.

use zeroize::Zeroizing;

/// Whether Touch ID unlock can be set up here; `Err` says why not (display-ready).
pub type Availability = Result<(), String>;

#[cfg(target_os = "macos")]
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

    fn opts(account: &str) -> PasswordOptions {
        let mut o = PasswordOptions::new_generic_password(KEYCHAIN_SERVICE, account);
        o.use_protected_keychain();
        o
    }

    fn describe(e: security_framework::base::Error) -> String {
        match e.code() {
            MISSING_ENTITLEMENT => {
                "Touch ID unlock needs a signed rainshadow build with a keychain access group \
                                    (this build isn't); use the passcode"
                    .into()
            }
            USER_CANCELED => "Touch ID was cancelled".into(),
            AUTH_FAILED => "Touch ID didn't match".into(),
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
        o.set_label("rainshadow data key (Touch ID unlock)");
        set_generic_password_options(key, o).map_err(describe)
    }

    /// Shows the Touch ID prompt. `Ok(None)` if the item is gone (e.g. fingerprints changed).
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

    pub fn probe() -> super::Availability {
        let account = format!("probe-{}", std::process::id());
        let r = store(&account, &[0u8; 32]);
        delete(&account);
        r
    }
}

/// Other platforms: no biometric unlock yet (Windows Hello and Linux secret services would
/// each need their own wrapping-key store), so `availability()` is `Err` and the UI hides
/// the option; the passcode path is complete on its own.
#[cfg(not(target_os = "macos"))]
mod imp {
    use zeroize::Zeroizing;
    const NO: &str = "Biometric unlock isn't available on this platform yet";
    pub fn store(_: &str, _: &[u8; 32]) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn load(_: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        Err(NO.into())
    }
    pub fn delete(_: &str) {}
    pub fn probe() -> super::Availability {
        Err(NO.into())
    }
}

/// Store a wrapping key (no prompt).
pub fn store(account: &str, key: &[u8; 32]) -> Result<(), String> {
    imp::store(account, key)
}

/// Read a wrapping key; shows the Touch ID prompt. Blocks: call off the async runtime.
pub fn load(account: &str) -> Result<Option<Zeroizing<[u8; 32]>>, String> {
    Ok(imp::load(account)?.and_then(|v| <[u8; 32]>::try_from(&v[..]).ok().map(Zeroizing::new)))
}

pub fn delete(account: &str) {
    imp::delete(account)
}

/// Can a Touch ID item be stored here? Cached: the answer depends on the build's signature.
pub fn availability() -> Availability {
    static CACHE: std::sync::OnceLock<Availability> = std::sync::OnceLock::new();
    CACHE.get_or_init(imp::probe).clone()
}

#[cfg(test)]
mod tests {
    #[test]
    fn unsigned_test_binary_reports_why_touch_id_is_unavailable() {
        // `cargo test` binaries aren't signed with a keychain access group, so this must
        // degrade to a readable reason instead of failing or prompting.
        match super::availability() {
            Ok(()) => eprintln!("Touch ID keychain available (signed environment)"),
            Err(why) => {
                assert!(!why.is_empty());
                eprintln!("Touch ID unavailable: {why}");
            }
        }
    }
}
