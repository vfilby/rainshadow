//! Optional encryption at rest for the client data dir (SPEC §9.1).
//!
//! * A random 32-byte **data key** (DEK) encrypts every private file (`state.json`,
//!   `openmls.json`, `local.json`, `history/*.jsonl`, `tui-state`) with XChaCha20-Poly1305. Each file is
//!   `MAGIC ‖ version ‖ nonce ‖ ciphertext`, and the AAD binds the header and the file's path
//!   inside the data dir, so files can't be swapped for one another.
//! * History file names are a hash of the buffer (`store::buffer_key`) that any network
//!   member could recompute (network group ID + channel name or peer member ID). In an
//!   encrypted dir that 16-byte name is itself encrypted ([`disk_rel`]), so the file list
//!   doesn't reveal which queries or closed channels you have.
//! * `vault.json` holds the DEK *wrapped* (XChaCha20-Poly1305) under one or more keys: a
//!   passcode (Argon2id, parameters and salt stored next to it) and optionally a key kept in
//!   the macOS Keychain (Touch ID). Changing the passcode or adding Touch ID only rewraps the
//!   DEK. The vault holds no secret in the clear.
//! * Turning encryption on or off rewrites every private file. That is crash-safe: new
//!   versions go to `*.migrating`, then `migration.json` is written atomically (the commit
//!   point), then the new files are renamed over the old ones. An interrupted run is undone
//!   (before the commit) or finished (after it) by the next [`inspect`] / `Client::open`,
//!   so the dir is never left in a mixed state that can't be read.
//!
//! There is no recovery: forget the passcode (and lose Touch ID) and the data is gone.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aes::Aes256;
use aes::cipher::{BlockDecrypt, BlockEncrypt};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rainshadow_proto::b64::B64;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::api::{ClientError, Result};
use crate::store::{storage_err, write_atomic};

/// First bytes of every encrypted file. Plaintext files start with `{`, `[` or a letter.
pub const MAGIC: &[u8; 4] = b"RSAR";
/// File format version (the byte after [`MAGIC`]).
pub const FILE_VERSION: u8 = 1;
const NONCE_LEN: usize = 24;
const HEADER_LEN: usize = MAGIC.len() + 1 + NONCE_LEN;

pub const VAULT_FILE: &str = "vault.json";
const MIGRATION_FILE: &str = "migration.json";
const MIGRATING_EXT: &str = "migrating";

/// Files in the data dir (relative paths) that hold private data, besides those in
/// [`PRIVATE_DIRS`]. `tui.conf` (display settings) and `lock` (a pid) stay plaintext on purpose.
pub const PRIVATE_FILES: &[&str] = &["state.json", "openmls.json", "tui-state", "local.json"];

/// Subdirectories whose files (by extension) are private: buffer histories and the cache of
/// shared files (SPEC §8.8).
pub const PRIVATE_DIRS: &[(&str, &str)] = &[("history", ".jsonl"), ("files", ".bin")];

fn sync_private_dirs(dir: &Path) {
    for (sub, _) in PRIVATE_DIRS {
        sync_dir(&dir.join(sub));
    }
}

/// Shortest passcode accepted when setting one.
pub const MIN_PASSCODE_LEN: usize = 8;

// ---------------------------------------------------------------------------------------
// keys
// ---------------------------------------------------------------------------------------

/// The data key (DEK). Cheap to clone; the bytes are zeroed when the last clone is dropped.
/// Never leaves the process except wrapped (vault).
#[derive(Clone)]
pub struct DataKey(Arc<Zeroizing<[u8; 32]>>);

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataKey(…)")
    }
}

impl PartialEq for DataKey {
    fn eq(&self, o: &Self) -> bool {
        self.key_id() == o.key_id()
    }
}

impl DataKey {
    fn generate() -> Self {
        let mut k = Zeroizing::new([0u8; 32]);
        rand::rngs::OsRng.fill_bytes(&mut k[..]);
        DataKey(Arc::new(k))
    }

    fn from_bytes(b: &[u8]) -> Option<Self> {
        let arr: [u8; 32] = b.try_into().ok()?;
        Some(DataKey(Arc::new(Zeroizing::new(arr))))
    }

    fn derive(&self, label: &str) -> Zeroizing<[u8; 32]> {
        let hk = Hkdf::<Sha256>::new(None, &self.0[..]);
        let mut out = Zeroizing::new([0u8; 32]);
        hk.expand(label.as_bytes(), &mut out[..])
            .expect("32 bytes is a valid HKDF length");
        out
    }

    /// Public, one-way identifier of this key (stored in the vault to catch a mismatched key).
    fn key_id(&self) -> [u8; 16] {
        let d = self.derive("rainshadow/v1/at-rest/key-id");
        d[..16].try_into().expect("16 of 32")
    }

    fn file_cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(self.derive("rainshadow/v1/at-rest/file")[..].into())
    }

    /// AES-256 as a keyed permutation of one 16-byte block: history file names.
    fn name_cipher(&self) -> Aes256 {
        Aes256::new(self.derive("rainshadow/v1/at-rest/history-name")[..].into())
    }
}

/// The 16 bytes of a `history/<32 lowercase hex>.jsonl` name.
fn history_stem(rel: &str) -> Option<[u8; 16]> {
    let h = rel.strip_prefix("history/")?.strip_suffix(".jsonl")?;
    if h.len() != 32
        || !h
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn history_name(stem: [u8; 16], key: &DataKey, encrypt: bool) -> String {
    let mut b = stem.into();
    if encrypt {
        key.name_cipher().encrypt_block(&mut b);
    } else {
        key.name_cipher().decrypt_block(&mut b);
    }
    format!("history/{}.jsonl", crate::store::hex(&b))
}

/// Where the private file `rel` lives on disk: `rel` itself, except that in an encrypted dir
/// a history file's name is encrypted (deterministically, so a buffer keeps its file).
pub fn disk_rel(key: Option<&DataKey>, rel: &str) -> String {
    match (key, history_stem(rel)) {
        (Some(k), Some(stem)) => history_name(stem, k, true),
        _ => rel.to_string(),
    }
}

/// Inverse of [`disk_rel`].
fn logical_rel(key: Option<&DataKey>, disk: &str) -> String {
    match (key, history_stem(disk)) {
        (Some(k), Some(stem)) => history_name(stem, k, false),
        _ => disk.to_string(),
    }
}

fn file_aad(header: &[u8], rel: &str) -> Vec<u8> {
    let mut aad = b"rainshadow/v1/at-rest/file\0".to_vec();
    aad.extend_from_slice(header);
    aad.extend_from_slice(rel.as_bytes());
    aad
}

/// Does `bytes` look like an encrypted file?
pub fn is_encrypted(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// Encrypt the contents of `rel` (path relative to the data dir, `/`-separated).
pub fn seal_file(key: &DataKey, rel: &str, plain: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let mut out = Vec::with_capacity(HEADER_LEN + plain.len() + 16);
    out.extend_from_slice(MAGIC);
    out.push(FILE_VERSION);
    out.extend_from_slice(&nonce);
    let aad = file_aad(&out, rel);
    let ct = key
        .file_cipher()
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: &aad,
            },
        )
        .map_err(|_| ClientError::Storage(format!("{rel}: encryption failed")))?;
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypt a file written by [`seal_file`] for the same `rel`. Any change to the header,
/// ciphertext or name, or the wrong key, is an error.
pub fn open_file(key: &DataKey, rel: &str, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let bad = |why: &str| ClientError::Storage(format!("{rel}: {why}"));
    if !is_encrypted(bytes) {
        return Err(bad(
            "not encrypted, but this data dir is (was it replaced?)",
        ));
    }
    if bytes.len() < HEADER_LEN + 16 {
        return Err(bad("encrypted file is truncated"));
    }
    if bytes[MAGIC.len()] != FILE_VERSION {
        return Err(bad(
            "unknown encrypted file version (made by a newer rainshadow?)",
        ));
    }
    let (header, ct) = bytes.split_at(HEADER_LEN);
    let nonce = &header[MAGIC.len() + 1..];
    let aad = file_aad(header, rel);
    key.file_cipher()
        .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: &aad })
        .map(Zeroizing::new)
        .map_err(|_| bad("can't decrypt (damaged, tampered with, or moved from another file)"))
}

/// Read a private file; `Ok(None)` if it doesn't exist. With a key the file must be
/// encrypted; without one it must not be.
pub fn read_file(
    dir: &Path,
    rel: &str,
    key: Option<&DataKey>,
) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let bytes = match std::fs::read(dir.join(disk_rel(key, rel))) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(storage_err(e)),
    };
    match key {
        Some(k) => open_file(k, rel, &bytes).map(Some),
        // Our own JSON and text files never start with the magic; a cached shared file
        // (`files/`) holds whatever a peer sent, so it is never sniffed: otherwise an
        // attachment starting with "RSAR" would make this dir refuse to encrypt.
        None if !rel.starts_with("files/") && is_encrypted(&bytes) => Err(ClientError::Storage(format!(
            "{rel} is encrypted but the data dir has no {VAULT_FILE}"
        ))),
        None => Ok(Some(Zeroizing::new(bytes))),
    }
}

/// Write a private file atomically (tmp + rename; the tmp file is already ciphertext).
pub fn write_file(dir: &Path, rel: &str, key: Option<&DataKey>, plain: &[u8]) -> Result<()> {
    let path = dir.join(disk_rel(key, rel));
    match key {
        Some(k) => write_atomic(&path, &seal_file(k, rel, plain)?),
        None => write_atomic(&path, plain),
    }
}

// ---------------------------------------------------------------------------------------
// vault
// ---------------------------------------------------------------------------------------

/// Argon2id cost. Stored with each passcode wrapping, so it can be raised later without
/// breaking existing vaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Iterations.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

impl KdfParams {
    /// 64 MiB, 3 passes, 1 lane (RFC 9106 §4's second recommended option, single lane).
    pub const DEFAULT: KdfParams = KdfParams {
        m_kib: 64 * 1024,
        t: 3,
        p: 1,
    };

    /// Cheap parameters for tests only. Never use them for real data.
    #[doc(hidden)]
    pub const INSECURE_TEST: KdfParams = KdfParams {
        m_kib: 64,
        t: 1,
        p: 1,
    };

    /// Refuse absurd costs from a (possibly tampered) vault before allocating anything.
    fn check(&self) -> Result<()> {
        if !(8..=4 * 1024 * 1024).contains(&self.m_kib)
            || !(1..=64).contains(&self.t)
            || !(1..=16).contains(&self.p)
        {
            return Err(ClientError::Storage(format!(
                "{VAULT_FILE}: unsupported key derivation parameters"
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Kdf {
    /// Always "argon2id" (version 0x13).
    alg: String,
    #[serde(flatten)]
    params: KdfParams,
    salt: B64,
}

/// One way to unwrap the DEK.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Wrap {
    Passcode {
        kdf: Kdf,
        nonce: B64,
        wrapped: B64,
    },
    /// The wrapping key lives in the macOS Keychain under `account` (service
    /// [`KEYCHAIN_SERVICE`]), readable only after Touch ID.
    Keychain {
        account: String,
        nonce: B64,
        wrapped: B64,
    },
}

/// Keychain service name for wrapping keys.
pub const KEYCHAIN_SERVICE: &str = "rainshadow data key";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Vault {
    /// Vault format version.
    v: u32,
    /// Random, binds wrappings to this vault.
    id: B64,
    /// [`DataKey::key_id`] of the DEK, so a key from elsewhere is refused up front.
    key_id: B64,
    keys: Vec<Wrap>,
}

fn wrap_aad(vault_id: &[u8], kind: &str) -> Vec<u8> {
    let mut aad = b"rainshadow/v1/at-rest/wrap\0".to_vec();
    aad.extend_from_slice(vault_id);
    aad.extend_from_slice(kind.as_bytes());
    aad
}

fn wrap(kek: &[u8; 32], vault_id: &[u8], kind: &str, dek: &DataKey) -> (B64, B64) {
    let mut nonce = [0u8; NONCE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let ct = XChaCha20Poly1305::new(kek.into())
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &dek.0[..],
                aad: &wrap_aad(vault_id, kind),
            },
        )
        .expect("XChaCha20-Poly1305 encryption of 32 bytes can't fail");
    (B64(nonce.to_vec()), B64(ct))
}

fn unwrap(
    kek: &[u8; 32],
    vault_id: &[u8],
    kind: &str,
    nonce: &B64,
    wrapped: &B64,
) -> Option<DataKey> {
    if nonce.0.len() != NONCE_LEN {
        return None;
    }
    let pt = Zeroizing::new(
        XChaCha20Poly1305::new(kek.into())
            .decrypt(
                XNonce::from_slice(&nonce.0),
                Payload {
                    msg: &wrapped.0,
                    aad: &wrap_aad(vault_id, kind),
                },
            )
            .ok()?,
    );
    DataKey::from_bytes(&pt)
}

fn derive_passcode_key(passcode: &str, salt: &[u8], p: KdfParams) -> Result<Zeroizing<[u8; 32]>> {
    p.check()?;
    let params = argon2::Params::new(p.m_kib, p.t, p.p, Some(32))
        .map_err(|e| ClientError::Storage(format!("argon2 parameters: {e}")))?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; 32]);
    a.hash_password_into(passcode.as_bytes(), salt, &mut out[..])
        .map_err(|e| ClientError::Storage(format!("argon2: {e}")))?;
    Ok(out)
}

fn passcode_wrap(
    passcode: &str,
    vault_id: &[u8],
    dek: &DataKey,
    params: KdfParams,
) -> Result<Wrap> {
    let mut salt = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    let kek = derive_passcode_key(passcode, &salt, params)?;
    let (nonce, wrapped) = wrap(&kek, vault_id, "passcode", dek);
    Ok(Wrap::Passcode {
        kdf: Kdf {
            alg: "argon2id".into(),
            params,
            salt: B64(salt.to_vec()),
        },
        nonce,
        wrapped,
    })
}

/// Is `p` acceptable as a new passcode?
pub fn check_new_passcode(p: &str) -> Result<()> {
    if p.chars().count() < MIN_PASSCODE_LEN {
        return Err(ClientError::Invalid(format!(
            "the passcode needs at least {MIN_PASSCODE_LEN} characters"
        )));
    }
    Ok(())
}

impl Vault {
    fn new(dek: &DataKey, passcode: &str, params: KdfParams) -> Result<Vault> {
        let mut id = vec![0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut id);
        let w = passcode_wrap(passcode, &id, dek, params)?;
        Ok(Vault {
            v: 1,
            id: B64(id),
            key_id: B64(dek.key_id().to_vec()),
            keys: vec![w],
        })
    }

    fn load(dir: &Path) -> Result<Option<Vault>> {
        match std::fs::read(dir.join(VAULT_FILE)) {
            Ok(b) => {
                let v: Vault = serde_json::from_slice(&b)
                    .map_err(|e| ClientError::Storage(format!("{VAULT_FILE}: {e}")))?;
                if v.v != 1 {
                    return Err(ClientError::Storage(format!(
                        "{VAULT_FILE}: unknown version {}",
                        v.v
                    )));
                }
                Ok(Some(v))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(storage_err(e)),
        }
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(|e| ClientError::Storage(e.to_string()))
    }

    fn save(&self, dir: &Path) -> Result<()> {
        write_atomic(&dir.join(VAULT_FILE), &self.bytes()?)?;
        sync_dir(dir);
        Ok(())
    }

    fn accept(&self, k: DataKey) -> Result<DataKey> {
        if k.key_id()[..] != self.key_id.0[..] {
            return Err(ClientError::Storage(format!(
                "{VAULT_FILE}: data key doesn't match"
            )));
        }
        Ok(k)
    }

    fn unlock_passcode(&self, passcode: &str) -> Result<DataKey> {
        for w in &self.keys {
            if let Wrap::Passcode {
                kdf,
                nonce,
                wrapped,
            } = w
            {
                if kdf.alg != "argon2id" {
                    return Err(ClientError::Storage(format!(
                        "{VAULT_FILE}: unknown KDF {}",
                        kdf.alg
                    )));
                }
                let kek = derive_passcode_key(passcode, &kdf.salt.0, kdf.params)?;
                return match unwrap(&kek, &self.id.0, "passcode", nonce, wrapped) {
                    Some(k) => self.accept(k),
                    None => Err(ClientError::WrongPasscode),
                };
            }
        }
        Err(ClientError::Storage(format!(
            "{VAULT_FILE} has no passcode"
        )))
    }

    fn keychain(&self) -> Option<(&str, &B64, &B64)> {
        self.keys.iter().find_map(|w| match w {
            Wrap::Keychain {
                account,
                nonce,
                wrapped,
            } => Some((account.as_str(), nonce, wrapped)),
            _ => None,
        })
    }
}

/// Encryption status of a data dir.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AtRest {
    /// No vault: files are plaintext (0600). Also a new, empty dir.
    Plaintext,
    /// Needs the passcode (or Touch ID) before a client can open it.
    Encrypted {
        /// Keychain account of the Touch ID wrapping, if one is set up.
        keychain: Option<String>,
    },
}

impl AtRest {
    pub fn is_encrypted(&self) -> bool {
        matches!(self, AtRest::Encrypted { .. })
    }
}

/// Status of `dir`. Takes the data-dir lock briefly to finish or undo an interrupted
/// migration first, so it fails with [`ClientError::Locked`] while another client has it.
pub fn inspect(dir: &Path) -> Result<AtRest> {
    if !dir.exists() {
        return Ok(AtRest::Plaintext);
    }
    let lock = crate::store::lock_data_dir(dir)?;
    let out = inspect_locked(dir);
    drop(lock);
    out
}

/// True if `dir` holds no rainshadow data yet (no vault, no state files): a first run.
/// Clients create such a dir encrypted unless the user opts out (SPEC §9.1). Takes the
/// data-dir lock briefly, like [`inspect`].
pub fn is_new(dir: &Path) -> Result<bool> {
    if !dir.exists() {
        return Ok(true);
    }
    let lock = crate::store::lock_data_dir(dir)?;
    recover(dir)?;
    let new = Vault::load(dir)?.is_none() && private_files(dir)?.is_empty();
    drop(lock);
    Ok(new)
}

pub(crate) fn inspect_locked(dir: &Path) -> Result<AtRest> {
    recover(dir)?;
    Ok(match Vault::load(dir)? {
        None => AtRest::Plaintext,
        Some(v) => AtRest::Encrypted {
            keychain: v.keychain().map(|(a, _, _)| a.to_string()),
        },
    })
}

/// Unlock with the passcode (slow on purpose: Argon2id). [`ClientError::WrongPasscode`] if
/// it doesn't match. The result goes into `ClientConfig::data_key`.
pub fn unlock(dir: &Path, passcode: &str) -> Result<DataKey> {
    let v = Vault::load(dir)?
        .ok_or_else(|| ClientError::Invalid("this data dir isn't encrypted".into()))?;
    v.unlock_passcode(passcode)
}

/// Start a new data dir that is encrypted from the first byte: a vault with a fresh data key
/// wrapped under `passcode`, before any client has written identity keys or state in
/// plaintext (`Client::enable_encryption` rewrites an existing dir instead, which leaves the
/// old plaintext to the filesystem). The result goes into `ClientConfig::data_key`. Refuses a
/// dir that already has a vault or state.
pub fn create_encrypted(dir: &Path, passcode: &str, params: KdfParams) -> Result<DataKey> {
    check_new_passcode(passcode)?;
    let lock = crate::store::lock_data_dir(dir)?;
    recover(dir)?;
    if Vault::load(dir)?.is_some() || !private_files(dir)?.is_empty() {
        return Err(ClientError::Invalid(format!(
            "{} already has rainshadow data",
            dir.display()
        )));
    }
    let dek = new_key();
    enable_with(dir, &dek, passcode, params)?;
    drop(lock);
    Ok(dek)
}

/// Unlock with the Keychain-held wrapping key (after Touch ID). `None` if the vault has no
/// Keychain wrapping or the key doesn't fit it.
pub fn unlock_with_keychain_key(dir: &Path, kek: &[u8; 32]) -> Result<Option<DataKey>> {
    let Some(v) = Vault::load(dir)? else {
        return Ok(None);
    };
    let Some((_, nonce, wrapped)) = v.keychain() else {
        return Ok(None);
    };
    match unwrap(kek, &v.id.0, "keychain", nonce, wrapped) {
        Some(k) => v.accept(k).map(Some),
        None => Ok(None),
    }
}

// The rest runs with the data-dir lock held (by the engine).

/// Is `dir` encrypted with `key`? Errors if the dir needs a key it wasn't given, or the
/// other way round.
pub(crate) fn check_key(dir: &Path, key: Option<&DataKey>) -> Result<()> {
    match (Vault::load(dir)?, key) {
        (None, None) => Ok(()),
        (Some(v), Some(k)) => v.accept(k.clone()).map(|_| ()),
        (Some(_), None) => Err(ClientError::Encrypted(format!(
            "{} is encrypted; unlock it with the passcode first",
            dir.display()
        ))),
        (None, Some(_)) => Err(ClientError::Invalid(format!(
            "{} isn't encrypted",
            dir.display()
        ))),
    }
}

/// A fresh random data key.
pub(crate) fn new_key() -> DataKey {
    DataKey::generate()
}

/// A random key for other crates' tests (real keys come from [`unlock`]).
#[doc(hidden)]
pub fn random_key_for_tests() -> DataKey {
    DataKey::generate()
}

/// Turn encryption on with the new key `dek`: vault with a passcode wrapping, every private
/// file rewritten encrypted. On error, [`recover`] + [`check_key`] tell whether it took.
pub(crate) fn enable_with(
    dir: &Path,
    dek: &DataKey,
    passcode: &str,
    params: KdfParams,
) -> Result<()> {
    check_new_passcode(passcode)?;
    if Vault::load(dir)?.is_some() {
        return Err(ClientError::Invalid(
            "the data dir is already encrypted".into(),
        ));
    }
    let vault = Vault::new(dek, passcode, params)?;
    migrate(dir, None, Some((dek, &vault)))
}

#[cfg(test)]
fn enable(dir: &Path, passcode: &str, params: KdfParams) -> Result<DataKey> {
    let dek = new_key();
    enable_with(dir, &dek, passcode, params)?;
    Ok(dek)
}

/// Turn encryption off (needs the passcode): every file rewritten as plaintext, vault
/// removed. Returns the Keychain account that was in use, for the caller to delete.
pub(crate) fn disable(dir: &Path, current: &DataKey, passcode: &str) -> Result<Option<String>> {
    let v = Vault::load(dir)?
        .ok_or_else(|| ClientError::Invalid("the data dir isn't encrypted".into()))?;
    if v.unlock_passcode(passcode)? != *current {
        return Err(ClientError::WrongPasscode);
    }
    let account = v.keychain().map(|(a, _, _)| a.to_string());
    migrate(dir, Some(current), None)?;
    Ok(account)
}

/// Replace the passcode wrapping (needs the old passcode). Other wrappings stay.
pub(crate) fn change_passcode(
    dir: &Path,
    current: &DataKey,
    old: &str,
    new: &str,
    params: KdfParams,
) -> Result<()> {
    check_new_passcode(new)?;
    let mut v = Vault::load(dir)?
        .ok_or_else(|| ClientError::Invalid("the data dir isn't encrypted".into()))?;
    if v.unlock_passcode(old)? != *current {
        return Err(ClientError::WrongPasscode);
    }
    let w = passcode_wrap(new, &v.id.0, current, params)?;
    v.keys.retain(|w| !matches!(w, Wrap::Passcode { .. }));
    v.keys.insert(0, w);
    v.save(dir)
}

/// Add (or replace) the Keychain wrapping. `store(account, kek)` must put the key in the
/// Keychain; the vault only changes if it succeeds. Returns the previous account, if any,
/// for the caller to delete.
pub(crate) fn add_keychain(
    dir: &Path,
    current: &DataKey,
    store: impl FnOnce(&str, &[u8; 32]) -> std::result::Result<(), String>,
) -> Result<Option<String>> {
    let mut v = Vault::load(dir)?
        .ok_or_else(|| ClientError::Invalid("the data dir isn't encrypted".into()))?;
    v.accept(current.clone())?;
    let mut kek = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.fill_bytes(&mut kek[..]);
    let mut acct = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut acct);
    let account = crate::store::hex(&acct);
    store(&account, &kek).map_err(ClientError::Storage)?;
    let old = v.keychain().map(|(a, _, _)| a.to_string());
    let (nonce, wrapped) = wrap(&kek, &v.id.0, "keychain", current);
    v.keys.retain(|w| !matches!(w, Wrap::Keychain { .. }));
    v.keys.push(Wrap::Keychain {
        account,
        nonce,
        wrapped,
    });
    v.save(dir)?;
    Ok(old)
}

/// Remove the Keychain wrapping; returns its account for the caller to delete.
pub(crate) fn remove_keychain(dir: &Path) -> Result<Option<String>> {
    let Some(mut v) = Vault::load(dir)? else {
        return Ok(None);
    };
    let old = v.keychain().map(|(a, _, _)| a.to_string());
    if old.is_some() {
        v.keys.retain(|w| !matches!(w, Wrap::Keychain { .. }));
        v.save(dir)?;
    }
    Ok(old)
}

// ---------------------------------------------------------------------------------------
// migration (plaintext <-> encrypted)
// ---------------------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct Migration {
    /// Files (relative) whose `*.migrating` version replaces them.
    files: Vec<String>,
    /// Files to delete once the new ones are in place.
    remove: Vec<String>,
}

fn migrating(dir: &Path, rel: &str) -> PathBuf {
    let mut s = dir.join(rel).into_os_string();
    s.push(".");
    s.push(MIGRATING_EXT);
    PathBuf::from(s)
}

/// fsync a directory so renames in it survive a crash (best effort).
fn sync_dir(dir: &Path) {
    if let Ok(f) = std::fs::File::open(dir) {
        let _ = f.sync_all();
    }
}

/// Every private file present in `dir`, relative.
fn private_files(dir: &Path) -> Result<Vec<String>> {
    let mut out: Vec<String> = PRIVATE_FILES
        .iter()
        .filter(|f| dir.join(f).is_file())
        .map(|f| f.to_string())
        .collect();
    for (sub, ext) in PRIVATE_DIRS {
        match std::fs::read_dir(dir.join(sub)) {
            Ok(rd) => {
                for e in rd {
                    let e = e.map_err(storage_err)?;
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.ends_with(ext) && e.file_type().map_err(storage_err)?.is_file() {
                        out.push(format!("{sub}/{name}"));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(storage_err(e)),
        }
    }
    out.sort();
    Ok(out)
}

fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for d in std::iter::once(dir.to_path_buf()).chain(PRIVATE_DIRS.iter().map(|(s, _)| dir.join(s))) {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str());
            if matches!(ext, Some("tmp") | Some(MIGRATING_EXT)) && p.is_file() {
                out.push(p);
            }
        }
    }
    out
}

/// Delete leftovers of an interrupted write or migration: `*.tmp` (may be plaintext from
/// before encryption was turned on) and uncommitted `*.migrating` files.
fn remove_leftovers(dir: &Path) {
    for p in leftovers(dir) {
        let _ = std::fs::remove_file(&p);
    }
}

/// Finish a committed migration (idempotent), or undo an uncommitted one.
pub(crate) fn recover(dir: &Path) -> Result<()> {
    match std::fs::read(dir.join(MIGRATION_FILE)) {
        Ok(b) => {
            let m = serde_json::from_slice::<Migration>(&b)
                .map_err(|e| ClientError::Storage(format!("{MIGRATION_FILE}: {e}")))?;
            roll_forward(dir, &m)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            for p in leftovers(dir) {
                if p.extension().and_then(|x| x.to_str()) == Some(MIGRATING_EXT) {
                    let _ = std::fs::remove_file(&p);
                }
            }
            Ok(())
        }
        Err(e) => Err(storage_err(e)),
    }
}

fn roll_forward(dir: &Path, m: &Migration) -> Result<()> {
    crash_point("recover")?;
    for rel in &m.files {
        let from = migrating(dir, rel);
        if from.exists() {
            std::fs::rename(&from, dir.join(rel)).map_err(storage_err)?;
        }
    }
    for rel in &m.remove {
        match std::fs::remove_file(dir.join(rel)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(storage_err(e)),
        }
    }
    sync_private_dirs(dir);
    sync_dir(dir);
    std::fs::remove_file(dir.join(MIGRATION_FILE)).map_err(storage_err)?;
    sync_dir(dir);
    remove_leftovers(dir);
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Test hook: fail a migration right before or right after its commit point
    /// (`before-commit`, `after-commit`), or the roll-forward that recovers one (`recover`).
    /// Several points, comma-separated, all fire.
    pub(crate) static CRASH_AT: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

fn crash_point(_at: &'static str) -> Result<()> {
    #[cfg(test)]
    if CRASH_AT.with(|c| c.get()).is_some_and(|s| s.split(',').any(|p| p == _at)) {
        return Err(ClientError::Storage(format!("simulated crash {_at}")));
    }
    Ok(())
}

/// Rewrite every private file from `from` (None = plaintext) to `to` (None = plaintext,
/// and remove the vault; Some = encrypt, and install this vault).
fn migrate(dir: &Path, from: Option<&DataKey>, to: Option<(&DataKey, &Vault)>) -> Result<()> {
    recover(dir)?;
    remove_leftovers(dir);
    let to_key = to.map(|(k, _)| k);
    let mut m = Migration {
        files: vec![],
        remove: vec![],
    };
    // 1. New versions next to the old ones. Nothing the next open reads has changed yet.
    //    History files change name too (`disk_rel`); the old names are removed last.
    for disk in private_files(dir)? {
        let rel = logical_rel(from, &disk);
        let plain = read_file(dir, &rel, from)?.unwrap_or_default();
        let out = match to_key {
            Some(k) => seal_file(k, &rel, &plain)?,
            None => plain.to_vec(),
        };
        let new_disk = disk_rel(to_key, &rel);
        crate::store::write_new_private(&migrating(dir, &new_disk), &out)?;
        if new_disk != disk {
            m.remove.push(disk);
        }
        m.files.push(new_disk);
    }
    match to {
        Some((_, vault)) => {
            crate::store::write_new_private(&migrating(dir, VAULT_FILE), &vault.bytes()?)?;
            m.files.push(VAULT_FILE.into());
        }
        None => m.remove.push(VAULT_FILE.into()),
    }
    sync_private_dirs(dir);
    sync_dir(dir);
    crash_point("before-commit")?;
    // 2. Commit point.
    write_atomic(
        &dir.join(MIGRATION_FILE),
        &serde_json::to_vec(&m).map_err(|e| ClientError::Storage(e.to_string()))?,
    )?;
    sync_dir(dir);
    crash_point("after-commit")?;
    // 3. Swap them in. The renames unlink the old versions (see SPEC §9.1 on snapshots
    //    and backups that may still hold them).
    roll_forward(dir, &m)
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: KdfParams = KdfParams::INSECURE_TEST;
    const HIST: &str = "history/00112233445566778899aabbccddeeff.jsonl";

    fn plain_dir() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("state.json"),
            br#"{"secret":"hunter2-state"}"#,
        )
        .unwrap();
        std::fs::write(d.path().join("openmls.json"), br#"[["a","signing-key"]]"#).unwrap();
        std::fs::write(
            d.path().join("tui-state"),
            "last_buffer = chan:00:#orcas\n",
        )
        .unwrap();
        std::fs::create_dir(d.path().join("history")).unwrap();
        std::fs::write(
            d.path().join("history/aa.jsonl"),
            "{\"text\":\"whistle\"}\n",
        )
        .unwrap();
        std::fs::write(d.path().join("history/bb.jsonl"), "{\"text\":\"click\"}\n").unwrap();
        // A real history name (buffer_key): encrypted in an encrypted dir.
        std::fs::write(d.path().join(HIST), "{\"text\":\"scarlet\"}\n").unwrap();
        // A plaintext temp file from a crashed write: must not survive encryption.
        std::fs::write(d.path().join("state.tmp"), b"hunter2-leftover").unwrap();
        d
    }

    fn all_bytes(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = vec![];
        for d in [dir.to_path_buf(), dir.join("history")] {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_file() {
                    out.push((e.path(), std::fs::read(e.path()).unwrap()));
                }
            }
        }
        out
    }

    fn contains(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn create_encrypted_starts_with_a_vault_and_refuses_existing_state() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("new");
        assert!(matches!(
            create_encrypted(&dir, "short", P),
            Err(ClientError::Invalid(_))
        ));
        let k = create_encrypted(&dir, "correct horse", P).unwrap();
        assert_eq!(inspect(&dir).unwrap(), AtRest::Encrypted { keychain: None });
        assert!(unlock(&dir, "correct horse").unwrap() == k);
        // A second time, or over a plaintext dir with state: refused, nothing changed.
        assert!(matches!(
            create_encrypted(&dir, "correct horse", P),
            Err(ClientError::Invalid(_))
        ));
        let p = plain_dir();
        assert!(create_encrypted(p.path(), "correct horse", P).is_err());
        assert_eq!(inspect(p.path()).unwrap(), AtRest::Plaintext);
    }

    #[test]
    fn is_new_only_without_vault_or_state() {
        let d = tempfile::tempdir().unwrap();
        // Missing, or there but empty: new.
        assert!(is_new(&d.path().join("missing")).unwrap());
        let empty = d.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        assert!(is_new(&empty).unwrap());
        // Encrypted from the start: not new.
        let enc = d.path().join("enc");
        create_encrypted(&enc, "correct horse", P).unwrap();
        assert!(!is_new(&enc).unwrap());
        // Plaintext with state: not new.
        let p = plain_dir();
        assert!(!is_new(p.path()).unwrap());
    }

    #[test]
    fn vault_roundtrip_and_wrong_passcode() {
        let d = plain_dir();
        assert_eq!(inspect(d.path()).unwrap(), AtRest::Plaintext);
        let k = enable(d.path(), "correct horse", P).unwrap();
        assert_eq!(
            inspect(d.path()).unwrap(),
            AtRest::Encrypted { keychain: None }
        );
        let k2 = unlock(d.path(), "correct horse").unwrap();
        assert!(k == k2);
        assert!(matches!(
            unlock(d.path(), "wrong horse"),
            Err(ClientError::WrongPasscode)
        ));
        assert!(matches!(
            unlock(d.path(), ""),
            Err(ClientError::WrongPasscode)
        ));
        // Every file decrypts back to the original, and no plaintext is left anywhere.
        assert_eq!(
            &read_file(d.path(), "state.json", Some(&k))
                .unwrap()
                .unwrap()[..],
            br#"{"secret":"hunter2-state"}"#
        );
        assert_eq!(
            &read_file(d.path(), "history/bb.jsonl", Some(&k))
                .unwrap()
                .unwrap()[..],
            b"{\"text\":\"click\"}\n"
        );
        for (p, b) in all_bytes(d.path()) {
            for needle in [
                &b"hunter2"[..],
                b"signing-key",
                b"orcas",
                b"whistle",
                b"click",
            ] {
                assert!(
                    !contains(&b, needle),
                    "{} leaks {:?}",
                    p.display(),
                    String::from_utf8_lossy(needle)
                );
            }
        }
        assert!(!d.path().join("state.tmp").exists());
        // Without the key the dir refuses to open, and plaintext reads refuse ciphertext.
        assert!(matches!(
            check_key(d.path(), None),
            Err(ClientError::Encrypted(_))
        ));
        assert!(read_file(d.path(), "state.json", None).is_err());
        assert!(check_key(d.path(), Some(&k)).is_ok());
        assert!(check_key(d.path(), Some(&DataKey::generate())).is_err());
    }

    #[test]
    fn short_passcode_refused() {
        let d = plain_dir();
        assert!(matches!(
            enable(d.path(), "short", P),
            Err(ClientError::Invalid(_))
        ));
        assert_eq!(inspect(d.path()).unwrap(), AtRest::Plaintext);
    }

    #[test]
    fn tampering_is_detected() {
        let d = tempfile::tempdir().unwrap();
        let k = DataKey::generate();
        write_file(d.path(), "state.json", Some(&k), b"{\"a\":1}").unwrap();
        write_file(d.path(), "history/x.jsonl", Some(&k), b"line\n").unwrap();
        let good = std::fs::read(d.path().join("state.json")).unwrap();
        // Ciphertext/tag, nonce, version and magic bytes.
        for i in [good.len() - 1, HEADER_LEN + 1, 10, 4, 0] {
            let mut bad = good.clone();
            bad[i] ^= 0x01;
            assert!(open_file(&k, "state.json", &bad).is_err(), "flip at {i}");
        }
        assert!(open_file(&k, "state.json", &good[..good.len() - 1]).is_err());
        assert!(open_file(&k, "state.json", &good[..HEADER_LEN]).is_err());
        // AAD: the same bytes under another name (file swap) don't open.
        std::fs::copy(
            d.path().join("state.json"),
            d.path().join("history/x.jsonl"),
        )
        .unwrap();
        assert!(read_file(d.path(), "history/x.jsonl", Some(&k)).is_err());
        assert!(open_file(&k, "openmls.json", &good).is_err());
        // Another key.
        assert!(open_file(&DataKey::generate(), "state.json", &good).is_err());
        assert_eq!(
            &open_file(&k, "state.json", &good).unwrap()[..],
            b"{\"a\":1}"
        );
    }

    #[test]
    fn tampered_vault_is_refused() {
        let d = plain_dir();
        enable(d.path(), "correct horse", P).unwrap();
        let path = d.path().join(VAULT_FILE);
        let orig = std::fs::read_to_string(&path).unwrap();
        // Another vault id (part of the wrapping AAD) makes the passcode fail.
        let mut v: serde_json::Value = serde_json::from_str(&orig).unwrap();
        v["id"] = serde_json::json!(rainshadow_proto::b64::encode(&[7u8; 16]));
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(matches!(
            unlock(d.path(), "correct horse"),
            Err(ClientError::WrongPasscode)
        ));
        // Absurd Argon2 cost is refused before allocating.
        let mut v: serde_json::Value = serde_json::from_str(&orig).unwrap();
        v["keys"][0]["kdf"]["m_kib"] = serde_json::json!(u32::MAX);
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(matches!(
            unlock(d.path(), "correct horse"),
            Err(ClientError::Storage(_))
        ));
        std::fs::write(&path, orig).unwrap();
        unlock(d.path(), "correct horse").unwrap();
    }

    #[test]
    fn passcode_change_and_keychain_wrap() {
        let d = plain_dir();
        let k = enable(d.path(), "first passcode", P).unwrap();
        assert!(matches!(
            change_passcode(d.path(), &k, "not it at all", "second passcode", P),
            Err(ClientError::WrongPasscode)
        ));
        change_passcode(d.path(), &k, "first passcode", "second passcode", P).unwrap();
        assert!(matches!(
            unlock(d.path(), "first passcode"),
            Err(ClientError::WrongPasscode)
        ));
        assert!(unlock(d.path(), "second passcode").unwrap() == k);
        // Files weren't touched: still readable with the same key.
        read_file(d.path(), "state.json", Some(&k))
            .unwrap()
            .unwrap();

        let mut kept = None;
        add_keychain(d.path(), &k, |acct, kek| {
            kept = Some((acct.to_string(), *kek));
            Ok(())
        })
        .unwrap();
        let (acct, kek) = kept.unwrap();
        assert_eq!(
            inspect(d.path()).unwrap(),
            AtRest::Encrypted {
                keychain: Some(acct.clone())
            }
        );
        assert!(unlock_with_keychain_key(d.path(), &kek).unwrap().unwrap() == k);
        assert!(
            unlock_with_keychain_key(d.path(), &[9u8; 32])
                .unwrap()
                .is_none()
        );
        // Changing the passcode keeps Touch ID working.
        change_passcode(d.path(), &k, "second passcode", "third passcode", P).unwrap();
        assert!(unlock_with_keychain_key(d.path(), &kek).unwrap().unwrap() == k);
        // A failing Keychain store leaves the vault as it was.
        assert!(add_keychain(d.path(), &k, |_, _| Err("no entitlement".into())).is_err());
        assert!(unlock_with_keychain_key(d.path(), &kek).unwrap().is_some());
        assert_eq!(remove_keychain(d.path()).unwrap(), Some(acct));
        assert!(unlock_with_keychain_key(d.path(), &kek).unwrap().is_none());
        assert!(unlock(d.path(), "third passcode").is_ok());
    }

    #[test]
    fn disable_decrypts_back() {
        let d = plain_dir();
        let k = enable(d.path(), "correct horse", P).unwrap();
        assert!(matches!(
            disable(d.path(), &k, "wrong horse!"),
            Err(ClientError::WrongPasscode)
        ));
        disable(d.path(), &k, "correct horse").unwrap();
        assert_eq!(inspect(d.path()).unwrap(), AtRest::Plaintext);
        assert!(!d.path().join(VAULT_FILE).exists());
        assert_eq!(
            std::fs::read(d.path().join("history/aa.jsonl")).unwrap(),
            b"{\"text\":\"whistle\"}\n"
        );
        assert_eq!(
            std::fs::read(d.path().join("tui-state")).unwrap(),
            b"last_buffer = chan:00:#orcas\n"
        );
    }

    #[test]
    fn interrupted_enable_before_commit_rolls_back() {
        let d = plain_dir();
        CRASH_AT.with(|c| c.set(Some("before-commit")));
        assert!(enable(d.path(), "correct horse", P).is_err());
        CRASH_AT.with(|c| c.set(None));
        assert!(migrating(d.path(), "state.json").exists());
        // The next open undoes it: still plaintext, originals intact, no leftovers.
        assert_eq!(inspect(d.path()).unwrap(), AtRest::Plaintext);
        assert!(!migrating(d.path(), "state.json").exists());
        assert!(!migrating(d.path(), VAULT_FILE).exists());
        assert_eq!(
            std::fs::read(d.path().join("state.json")).unwrap(),
            br#"{"secret":"hunter2-state"}"#
        );
        enable(d.path(), "correct horse", P).unwrap();
    }

    #[test]
    fn interrupted_enable_after_commit_rolls_forward() {
        let d = plain_dir();
        CRASH_AT.with(|c| c.set(Some("after-commit")));
        assert!(enable(d.path(), "correct horse", P).is_err());
        CRASH_AT.with(|c| c.set(None));
        // As if the crash came halfway through the renames.
        std::fs::rename(
            migrating(d.path(), "history/aa.jsonl"),
            d.path().join("history/aa.jsonl"),
        )
        .unwrap();
        assert!(!d.path().join(VAULT_FILE).exists());
        assert_eq!(
            inspect(d.path()).unwrap(),
            AtRest::Encrypted { keychain: None }
        );
        let k = unlock(d.path(), "correct horse").unwrap();
        for rel in [
            "state.json",
            "openmls.json",
            "tui-state",
            "history/aa.jsonl",
            "history/bb.jsonl",
            HIST,
        ] {
            read_file(d.path(), rel, Some(&k)).unwrap().unwrap();
        }
        assert!(
            !d.path().join(HIST).exists(),
            "the plaintext-named original is removed"
        );
        assert!(!d.path().join(MIGRATION_FILE).exists());
        assert!(leftovers(d.path()).is_empty());
    }

    #[test]
    fn history_names_are_encrypted() {
        let d = plain_dir();
        let k = enable(d.path(), "correct horse", P).unwrap();
        let disk = disk_rel(Some(&k), HIST);
        assert_ne!(disk, HIST);
        assert!(history_stem(&disk).is_some());
        assert!(!d.path().join(HIST).exists());
        assert!(d.path().join(&disk).exists());
        assert_eq!(logical_rel(Some(&k), &disk), HIST);
        assert_eq!(
            &read_file(d.path(), HIST, Some(&k)).unwrap().unwrap()[..],
            b"{\"text\":\"scarlet\"}\n"
        );
        // Deterministic per key, different across keys; other files keep their names.
        assert_eq!(disk_rel(Some(&k), HIST), disk);
        assert_ne!(disk_rel(Some(&DataKey::generate()), HIST), disk);
        assert_eq!(disk_rel(Some(&k), "state.json"), "state.json");
        assert_eq!(disk_rel(None, HIST), HIST);
        // Moved under another buffer's (encrypted) name, it doesn't open as that buffer.
        let other = "history/ffeeddccbbaa99887766554433221100.jsonl";
        let other_disk = disk_rel(Some(&k), other);
        std::fs::rename(d.path().join(&disk), d.path().join(&other_disk)).unwrap();
        assert!(read_file(d.path(), other, Some(&k)).is_err());
        std::fs::rename(d.path().join(&other_disk), d.path().join(&disk)).unwrap();
        // Decrypting brings the plain name back.
        disable(d.path(), &k, "correct horse").unwrap();
        assert!(!d.path().join(&disk).exists());
        assert_eq!(
            std::fs::read(d.path().join(HIST)).unwrap(),
            b"{\"text\":\"scarlet\"}\n"
        );
    }

    #[test]
    fn interrupted_disable_rolls_forward() {
        let d = plain_dir();
        let k = enable(d.path(), "correct horse", P).unwrap();
        CRASH_AT.with(|c| c.set(Some("after-commit")));
        assert!(disable(d.path(), &k, "correct horse").is_err());
        CRASH_AT.with(|c| c.set(None));
        assert_eq!(inspect(d.path()).unwrap(), AtRest::Plaintext);
        assert_eq!(
            std::fs::read(d.path().join("state.json")).unwrap(),
            br#"{"secret":"hunter2-state"}"#
        );
        assert_eq!(
            std::fs::read(d.path().join(HIST)).unwrap(),
            b"{\"text\":\"scarlet\"}\n"
        );
        assert_eq!(
            std::fs::read_dir(d.path().join("history")).unwrap().count(),
            3
        );
    }

    #[test]
    fn interrupted_disable_before_commit_stays_encrypted() {
        let d = plain_dir();
        let k = enable(d.path(), "correct horse", P).unwrap();
        CRASH_AT.with(|c| c.set(Some("before-commit")));
        assert!(disable(d.path(), &k, "correct horse").is_err());
        CRASH_AT.with(|c| c.set(None));
        // Plaintext copies sat in *.migrating; the next open deletes them.
        assert!(migrating(d.path(), "state.json").exists());
        assert_eq!(
            inspect(d.path()).unwrap(),
            AtRest::Encrypted { keychain: None }
        );
        assert!(leftovers(d.path()).is_empty());
        for (p, b) in all_bytes(d.path()) {
            assert!(!contains(&b, b"hunter2"), "{} leaks", p.display());
        }
        assert_eq!(
            &read_file(d.path(), HIST, Some(&k)).unwrap().unwrap()[..],
            b"{\"text\":\"scarlet\"}\n"
        );
    }

    #[test]
    fn default_params_are_strong() {
        let p = KdfParams::DEFAULT;
        assert!(p.m_kib >= 64 * 1024 && p.t >= 3);
        p.check().unwrap();
    }
}
