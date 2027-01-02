//! The bridge contract (GUI.md §7): Tauri commands that mirror `rainshadow_core::api`, plus
//! forwarding of core events to the webview on one channel, [`EVENT_CHANNEL`], and native
//! UI events (menu, notification click-through) on [`APP_CHANNEL`].
//!
//! * Commands are thin: convert DTOs → core types, call the [`Client`], convert back.
//!   No business logic lives here; anything both clients need belongs in `rainshadow-core`
//!   (or `rainshadow-commands` for input parsing) so the TUI gets it too.
//! * JS names are the Rust names (snake_case); arguments are camelCase on the JS side
//!   (Tauri's default), e.g. `invoke("send", { buffer, text, replyTo })`.
//! * Every command returns `Result<T, ErrorDto>`.
//! * If the core failed to open (e.g. the data dir is locked by the TUI), the app still
//!   runs: `app_info.startup_error` says why, core commands fail with kind `startup`, and
//!   `retry_startup` tries again.
//!
//! Changing anything here is a contract change: update `src/lib/api/backend.ts`, the mock,
//! and regenerate bindings (see `dto.rs`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use rainshadow_commands::Command;
use rainshadow_core::atrest::{self, AtRest, DataKey};
use rainshadow_core::{BufferId, Client, ClientConfig, Event, NetworkId};
use zeroize::Zeroizing;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::RwLock;
use tokio::sync::broadcast::error::RecvError;

use crate::attention::{Attention, ViewState};
use crate::dto::*;
use crate::{keychain, native};
use crate::settings::{self, MIN_POLL_MS, SettingsDto};

/// Core events (`listen("rainshadow://event", …)`), payload [`EventDto`].
pub const EVENT_CHANNEL: &str = "rainshadow://event";
/// Native UI events (`listen("rainshadow://app", …)`), payload [`AppEventDto`].
pub const APP_CHANNEL: &str = "rainshadow://app";

/// Managed Tauri state.
pub struct AppState {
    client: RwLock<Option<Client>>,
    startup_error: Mutex<Option<String>>,
    /// Core data dir: `RAINSHADOW_DATA_DIR` if set, else the Settings choice, else the default
    /// shared with the TUI. Changeable at runtime only while no client is running.
    data_dir: Mutex<PathBuf>,
    /// `RAINSHADOW_DATA_DIR` was set: the dir can't be changed from the UI.
    pub data_dir_from_env: bool,
    /// GUI settings live here (not in the core data dir).
    pub config_dir: PathBuf,
    /// `RAINSHADOW_POLL_MS` at launch; overrides the setting until changed in Settings.
    pub poll_override: Option<u64>,
    pub settings: Mutex<SettingsDto>,
    pub attention: Mutex<Attention>,
    /// Last known counts per buffer, for the dock badge (fed by `buffer_updated`).
    pub badge_buffers: Mutex<HashMap<BufferId, BufferDto>>,
    /// Network names (sanitized), so notification titles always say which network.
    pub network_names: Mutex<HashMap<NetworkId, String>>,
    /// The data dir is encrypted and waiting for `unlock` (SPEC §9.1); inside: the Keychain
    /// account of its Touch ID unlock, if it has one.
    locked: Mutex<Option<Option<String>>>,
    /// The data dir is new and waiting for the setup screen: `setup_encryption` (the
    /// default) or `skip_encryption` (SPEC §9.1).
    needs_setup: Mutex<bool>,
    /// Files `save_file` wrote this session: the only paths `reveal_file` shows and `open_file` opens.
    saved_files: Mutex<std::collections::HashSet<PathBuf>>,
}

impl AppState {
    pub fn new(env_data_dir: Option<PathBuf>, config_dir: PathBuf, poll_override: Option<u64>) -> Self {
        let settings = settings::load(&config_dir);
        let data_dir_from_env = env_data_dir.is_some();
        let data_dir = env_data_dir
            .or_else(|| settings.data_dir.as_ref().map(PathBuf::from))
            .unwrap_or_else(ClientConfig::default_data_dir);
        AppState {
            client: RwLock::new(None),
            startup_error: Mutex::new(None),
            data_dir: Mutex::new(data_dir),
            data_dir_from_env,
            config_dir,
            poll_override,
            settings: Mutex::new(settings),
            attention: Mutex::new(Attention::default()),
            badge_buffers: Mutex::new(HashMap::new()),
            network_names: Mutex::new(HashMap::new()),
            locked: Mutex::new(None),
            needs_setup: Mutex::new(false),
            saved_files: Mutex::new(Default::default()),
        }
    }

    /// The running client, or a `startup` error saying why there isn't one.
    pub async fn client(&self) -> R<Client> {
        if let Some(c) = self.client.read().await.as_ref() {
            return Ok(c.clone());
        }
        if self.locked.lock().expect("locked lock").is_some() {
            return Err(ErrorDto { kind: "encrypted".into(), message: "unlock rainshadow first".into() });
        }
        if *self.needs_setup.lock().expect("setup lock") {
            return Err(ErrorDto { kind: "setup".into(), message: "set up rainshadow first".into() });
        }
        let msg = self
            .startup_error
            .lock()
            .expect("startup lock")
            .clone()
            .unwrap_or_else(|| "rainshadow is still starting".into());
        Err(ErrorDto { kind: "startup".into(), message: msg })
    }

    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.lock().expect("data dir lock").clone()
    }

    fn poll_ms(&self) -> u64 {
        self.poll_override
            .unwrap_or_else(|| self.settings.lock().expect("settings lock").poll_ms)
            .max(MIN_POLL_MS)
    }

    /// Open the core client, start polling and event forwarding. On failure (typically
    /// `ClientError::Locked`) record the message for the UI instead of crashing. An
    /// encrypted data dir isn't opened: it's marked locked for the unlock screen.
    pub async fn start(&self, app: &AppHandle) -> Result<(), String> {
        self.start_with(app, None).await
    }

    /// [`AppState::start`] with the data key of an encrypted dir (from `unlock*`, or
    /// `setup_encryption` for a new one). Without a key, a new data dir isn't opened: it's
    /// marked for the setup screen, which encrypts it unless the user opts out (SPEC §9.1).
    pub async fn start_with(&self, app: &AppHandle, key: Option<DataKey>) -> Result<(), String> {
        self.open(app, key, false).await
    }

    /// `plaintext_ok`: the user chose "Continue without encryption" for a new dir.
    async fn open(&self, app: &AppHandle, key: Option<DataKey>, plaintext_ok: bool) -> Result<(), String> {
        let mut slot = self.client.write().await;
        if slot.is_some() {
            return Ok(());
        }
        let dir = self.data_dir();
        *self.needs_setup.lock().expect("setup lock") = false;
        if key.is_none() {
            let status = atrest::inspect(&dir).and_then(|s| match s {
                AtRest::Plaintext if !plaintext_ok => atrest::is_new(&dir).map(|new| (s, new)),
                s => Ok((s, false)),
            });
            match status {
                Ok((AtRest::Encrypted { keychain }, _)) => {
                    *self.locked.lock().expect("locked lock") = Some(keychain);
                    *self.startup_error.lock().expect("startup lock") = None;
                    return Err(format!("{} is encrypted; unlock it first", dir.display()));
                }
                Ok((AtRest::Plaintext, true)) => {
                    *self.locked.lock().expect("locked lock") = None;
                    *self.needs_setup.lock().expect("setup lock") = true;
                    *self.startup_error.lock().expect("startup lock") = None;
                    return Err(format!("{} is new; set it up first", dir.display()));
                }
                Ok((AtRest::Plaintext, false)) => *self.locked.lock().expect("locked lock") = None,
                Err(e) => {
                    // E.g. another client holds it; not "locked" in the encryption sense.
                    *self.locked.lock().expect("locked lock") = None;
                    let msg = e.to_string();
                    *self.startup_error.lock().expect("startup lock") = Some(msg.clone());
                    return Err(msg);
                }
            }
        }
        let mut cfg = ClientConfig::new(dir);
        cfg.poll_interval = Duration::from_millis(self.poll_ms());
        cfg.data_key = key;
        // Shared with the terminal client, which may open the same data dir (#28).
        cfg.at_rest_anchor = atrest::default_anchor();
        match Client::open(cfg).await {
            Ok(client) => {
                *self.locked.lock().expect("locked lock") = None;
                spawn_event_forwarder(app.clone(), &client);
                client.start();
                self.reload_tracked(&client).await;
                *slot = Some(client);
                *self.startup_error.lock().expect("startup lock") = None;
                drop(slot);
                native::refresh_badge(app);
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                *self.startup_error.lock().expect("startup lock") = Some(msg.clone());
                Err(msg)
            }
        }
    }

    /// Re-read what the native side tracks (buffer counts for the badge, network names for
    /// notification titles) from the client.
    async fn reload_tracked(&self, client: &Client) {
        let bufs: HashMap<_, _> = client.buffers().await.iter().map(|b| (b.id.clone(), BufferDto::from(b))).collect();
        *self.badge_buffers.lock().expect("badge lock") = bufs;
        let names: HashMap<_, _> =
            client.networks().await.iter().map(|n| (n.id, NetworkDto::from(n).name)).collect();
        *self.network_names.lock().expect("network names lock") = names;
    }

    pub async fn shutdown(&self) {
        if let Some(c) = self.client.write().await.take() {
            let _ = c.shutdown().await;
        }
    }
}

type R<T> = Result<T, ErrorDto>;

fn buf(b: &BufferRef) -> R<BufferId> {
    BufferId::try_from(b)
}

/// Forward every core event to the webview until the client shuts down, and drive the
/// native side effects (notifications, dock badge). On lag emit `Resync` so the UI
/// re-queries state.
pub fn spawn_event_forwarder(app: AppHandle, client: &Client) {
    let mut rx = client.subscribe();
    let client = client.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let _ = app.emit(EVENT_CHANNEL, EventDto::from(&ev));
                    on_core_event(&app, &ev);
                }
                Err(RecvError::Lagged(_)) => {
                    let _ = app.emit(EVENT_CHANNEL, EventDto::Resync);
                    resync_badge(&app, &client).await;
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}

fn on_core_event(app: &AppHandle, ev: &Event) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let badge_changed = match ev {
        Event::Line(l) => {
            native::maybe_notify(app, l);
            false
        }
        Event::BufferUpdated(b) | Event::BufferOpened(b) => {
            state.badge_buffers.lock().expect("badge lock").insert(b.id.clone(), b.into());
            true
        }
        Event::BufferClosed(b) => {
            state.badge_buffers.lock().expect("badge lock").remove(b);
            true
        }
        Event::BufferRenamed { from, to } => {
            let mut bufs = state.badge_buffers.lock().expect("badge lock");
            bufs.remove(from);
            bufs.insert(to.id.clone(), to.into());
            true
        }
        Event::NetworkJoined(n) | Event::NetworkUpdated(n) => {
            state.network_names.lock().expect("network names lock").insert(n.id, NetworkDto::from(n).name);
            false
        }
        Event::NetworkLeft(n) => {
            state.network_names.lock().expect("network names lock").remove(n);
            false
        }
        _ => false,
    };
    if badge_changed {
        native::refresh_badge(app);
    }
}

async fn resync_badge(app: &AppHandle, client: &Client) {
    let Some(state) = app.try_state::<AppState>() else { return };
    state.reload_tracked(client).await;
    native::refresh_badge(app);
}

// ----- app -----

#[tauri::command]
pub async fn app_info(state: State<'_, AppState>) -> R<AppInfoDto> {
    let locked = state.locked.lock().expect("locked lock").clone();
    Ok(AppInfoDto {
        version: rainshadow_version::LONG.into(),
        data_dir: state.data_dir().display().to_string(),
        data_dir_from_env: state.data_dir_from_env,
        poll_ms: state.poll_ms(),
        startup_error: state.startup_error.lock().expect("startup lock").clone(),
        locked: locked.is_some(),
        touch_id_unlock: matches!(locked, Some(Some(_))) && keychain::availability().is_ok(),
        needs_setup: *state.needs_setup.lock().expect("setup lock"),
        touch_id_available: keychain::availability().is_ok(),
        min_passcode_len: atrest::MIN_PASSCODE_LEN as u32,
        os: std::env::consts::OS.into(),
    })
}

fn setup_err() -> ErrorDto {
    ErrorDto::invalid("this data dir is already set up")
}

/// Setup screen (new data dir): create it encrypted with `passcode` from the first byte,
/// then start the core. Touch ID is a separate `set_touch_id` call once it's running.
/// Argon2id takes about a second; runs off the async runtime.
#[tauri::command]
pub async fn setup_encryption(app: AppHandle, state: State<'_, AppState>, passcode: String) -> R<AppInfoDto> {
    let passcode = Zeroizing::new(passcode);
    if !*state.needs_setup.lock().expect("setup lock") {
        return Err(setup_err());
    }
    let dir = state.data_dir();
    let key = tauri::async_runtime::spawn_blocking(move || {
        atrest::create_encrypted(&dir, &passcode, atrest::KdfParams::DEFAULT)
    })
    .await
    .map_err(|e| ErrorDto::invalid(e.to_string()))??;
    let _ = state.start_with(&app, Some(key)).await;
    app_info(state).await
}

/// Setup screen's opt-out: start the new data dir in plaintext. Opening it writes
/// `state.json`, so the dir isn't new any more and the setup screen doesn't come back
/// (Settings → Encryption can still turn encryption on later).
#[tauri::command]
pub async fn skip_encryption(app: AppHandle, state: State<'_, AppState>) -> R<AppInfoDto> {
    if !*state.needs_setup.lock().expect("setup lock") {
        return Err(setup_err());
    }
    let _ = state.open(&app, None, true).await;
    app_info(state).await
}

// ----- encryption at rest (SPEC §9.1) -----
// Passcodes arrive from the password field, are zeroized after use and never come back out.

fn locked_err() -> ErrorDto {
    ErrorDto::invalid("rainshadow isn't locked")
}

/// Unlock an encrypted data dir with its passcode and start the core. Wrong passcode:
/// error kind `wrong_passcode`. Argon2id takes about a second; runs off the async runtime.
#[tauri::command]
pub async fn unlock(app: AppHandle, state: State<'_, AppState>, passcode: String) -> R<AppInfoDto> {
    let passcode = Zeroizing::new(passcode);
    if state.locked.lock().expect("locked lock").is_none() {
        return Err(locked_err());
    }
    let dir = state.data_dir();
    let key = tauri::async_runtime::spawn_blocking(move || atrest::unlock(&dir, &passcode))
        .await
        .map_err(|e| ErrorDto::invalid(e.to_string()))??;
    let _ = state.start_with(&app, Some(key)).await;
    app_info(state).await
}

/// Unlock with Touch ID (shows the system prompt), then start the core.
#[tauri::command]
pub async fn unlock_touch_id(app: AppHandle, state: State<'_, AppState>) -> R<AppInfoDto> {
    let account = state.locked.lock().expect("locked lock").clone().ok_or_else(locked_err)?;
    let account = account.ok_or_else(|| ErrorDto::invalid("Touch ID unlock isn't set up; use the passcode"))?;
    let dir = state.data_dir();
    let key = tauri::async_runtime::spawn_blocking(move || -> R<DataKey> {
        let gone = || ErrorDto::invalid("Touch ID unlock no longer works (fingerprints changed?); use the passcode");
        let kek = keychain::load(&account).map_err(|m| ErrorDto { kind: "touch_id".into(), message: m })?.ok_or_else(gone)?;
        atrest::unlock_with_keychain_key(&dir, &kek)?.ok_or_else(gone)
    })
    .await
    .map_err(|e| ErrorDto::invalid(e.to_string()))??;
    let _ = state.start_with(&app, Some(key)).await;
    app_info(state).await
}

/// Settings → Encryption.
#[tauri::command]
pub async fn encryption_status(state: State<'_, AppState>) -> R<EncryptionDto> {
    let s = state.client().await?.encryption_status().await?;
    let avail = keychain::availability();
    Ok(EncryptionDto {
        encrypted: s.is_encrypted(),
        touch_id: matches!(s, AtRest::Encrypted { keychain: Some(_) }),
        touch_id_available: avail.is_ok(),
        touch_id_unavailable_reason: avail.err(),
        min_passcode_len: atrest::MIN_PASSCODE_LEN as u32,
    })
}

/// Encrypt the data dir with a new passcode (rewrites every file; the core pauses meanwhile).
#[tauri::command]
pub async fn enable_encryption(state: State<'_, AppState>, passcode: String) -> R<EncryptionDto> {
    let passcode = Zeroizing::new(passcode);
    state.client().await?.enable_encryption(&passcode).await?;
    encryption_status(state).await
}

/// Change the passcode (needs the current one). Touch ID keeps working.
#[tauri::command]
pub async fn change_passcode(state: State<'_, AppState>, old: String, new: String) -> R<EncryptionDto> {
    let (old, new) = (Zeroizing::new(old), Zeroizing::new(new));
    state.client().await?.change_passcode(&old, &new).await?;
    encryption_status(state).await
}

/// Decrypt the data dir back to plaintext files (needs the passcode); removes Touch ID unlock.
#[tauri::command]
pub async fn disable_encryption(state: State<'_, AppState>, passcode: String) -> R<EncryptionDto> {
    let passcode = Zeroizing::new(passcode);
    if let Some(account) = state.client().await?.disable_encryption(&passcode).await? {
        keychain::delete(&account);
    }
    encryption_status(state).await
}

/// Turn "Unlock with Touch ID" on or off (encrypted dirs only).
#[tauri::command]
pub async fn set_touch_id(state: State<'_, AppState>, enabled: bool) -> R<EncryptionDto> {
    let client = state.client().await?;
    let old = if enabled {
        keychain::availability().map_err(|m| ErrorDto { kind: "touch_id".into(), message: m })?;
        client.add_keychain_unlock(keychain::store).await?
    } else {
        client.remove_keychain_unlock().await?
    };
    if let Some(account) = old {
        keychain::delete(&account);
    }
    encryption_status(state).await
}

/// Try opening the core again (after the user closed the other rainshadow client).
#[tauri::command]
pub async fn retry_startup(app: AppHandle, state: State<'_, AppState>) -> R<AppInfoDto> {
    let _ = state.start(&app).await;
    app_info(state).await
}

/// Copy a secret (an invite link) and clear it after two minutes unless something else was
/// copied since (see `secret_clip`). On macOS it is also marked concealed and on Linux marked
/// as a password-manager secret, so clipboard managers and history tools skip it; Windows gets
/// the plain clipboard (clipboard history, if on, may keep it). Off macOS the clear only
/// happens if the clipboard still reads back as exactly that text.
#[tauri::command]
pub async fn copy_secret(app: AppHandle, text: String) -> R<()> {
    #[cfg(target_os = "macos")]
    {
        use crate::secret_clip;
        let io = |m: &str| ErrorDto { kind: "io".into(), message: m.into() };
        let (tx, rx) = tokio::sync::oneshot::channel();
        // AppKit wants the pasteboard on the main thread.
        app.run_on_main_thread(move || {
            let _ = tx.send(secret_clip::copy_concealed(&secret_clip::general(), &text));
        })
        .map_err(|_| io("clipboard unavailable"))?;
        let count = rx.await.ok().flatten().ok_or_else(|| io("couldn't write the clipboard"))?;
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(secret_clip::CLEAR_AFTER).await;
            let _ = app.run_on_main_thread(move || {
                secret_clip::clear_if_unchanged(&secret_clip::general(), count);
            });
        });
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        use crate::secret_clip;
        secret_clip::copy_excluded(&text)
            .map_err(|e| ErrorDto { kind: "io".into(), message: format!("couldn't write the clipboard: {e}") })?;
        let _ = app;
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(secret_clip::CLEAR_AFTER).await;
            let _ = tauri::async_runtime::spawn_blocking(move || secret_clip::clear_if_still(&text)).await;
        });
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        use tauri_plugin_clipboard_manager::ClipboardExt;
        app.clipboard()
            .write_text(text.clone())
            .map_err(|e| ErrorDto { kind: "io".into(), message: format!("couldn't write the clipboard: {e}") })?;
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(crate::secret_clip::CLEAR_AFTER).await;
            // No change count here: clear only if the clipboard still holds exactly our text.
            if app.clipboard().read_text().is_ok_and(|now| now == text) {
                let _ = app.clipboard().clear();
            }
        });
        Ok(())
    }
}

/// Show the core data dir in the file manager (Finder, Explorer, …).
#[tauri::command]
pub async fn reveal_data_dir(state: State<'_, AppState>) -> R<()> {
    let dir = state.data_dir();
    tauri_plugin_opener::open_path(&dir, None::<&str>)
        .map_err(|e| ErrorDto { kind: "io".into(), message: format!("opening {}: {e}", dir.display()) })
}

/// Switch to another core data dir and start (the locked-screen "use a different data
/// dir" path). Only while no client is running, and not when `RAINSHADOW_DATA_DIR` pins it.
/// The choice is saved in Settings; `None` goes back to the default dir.
#[tauri::command]
pub async fn use_data_dir(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
) -> R<AppInfoDto> {
    if state.data_dir_from_env {
        return Err(ErrorDto::invalid("the data dir is set by RAINSHADOW_DATA_DIR"));
    }
    if state.client.read().await.is_some() {
        return Err(ErrorDto::invalid("quit and reopen rainshadow to change the data dir"));
    }
    let dir = match path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => {
            let p = expand_home(p);
            if !p.is_absolute() {
                return Err(ErrorDto::invalid("use a full path, e.g. ~/rainshadow-gui"));
            }
            Some(p)
        }
        None => None,
    };
    let mut s = state.settings.lock().expect("settings lock").clone();
    s.data_dir = dir.as_ref().map(|p| p.display().to_string());
    settings::save(&state.config_dir, &s)?;
    *state.settings.lock().expect("settings lock") = s;
    *state.data_dir.lock().expect("data dir lock") = dir.unwrap_or_else(ClientConfig::default_data_dir);
    let _ = state.start(&app).await;
    app_info(state).await
}

/// What the UI calls "Show in …" on this platform (src/lib/platform.ts agrees).
fn file_manager() -> &'static str {
    match std::env::consts::OS {
        "macos" => "Finder",
        "windows" => "Explorer",
        _ => "Files",
    }
}

fn expand_home(p: &str) -> PathBuf {
    // HOME on macOS and Linux; Windows has USERPROFILE instead.
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match (p.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(p),
    }
}

/// Parse a composer line with the shared slash-command parser (same as the TUI).
/// Errors: kind `empty` for blank input, `usage` with the usage text otherwise.
#[tauri::command]
pub async fn parse_command(input: String) -> R<Command> {
    rainshadow_commands::parse(&input).map_err(|m| ErrorDto {
        kind: if m.is_empty() { "empty" } else { "usage" }.into(),
        message: m,
    })
}

/// Command names and usage lines, for autocomplete and /help.
#[tauri::command]
pub async fn command_help() -> R<Vec<(String, String)>> {
    Ok(rainshadow_commands::HELP
        .iter()
        .map(|(n, u)| (n.to_string(), u.to_string()))
        .collect())
}

/// The command receipt (C19): what `name` (`kick`, `network kick`, with or without `/`)
/// does, who sees it, what the server sees, undo, with argument values from `vars`
/// (`nick`, `chan`, `network`, `word`, `emoji`). `null`: no catalog text; show signature
/// and usage only.
#[tauri::command]
pub async fn command_effect(name: String, vars: Vec<(String, String)>) -> R<Option<CommandEffectDto>> {
    let vars: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Ok(rainshadow_commands::effects::effect(&name).map(|e| CommandEffectDto::new(e, &vars)))
}

/// Run one poll pass now (the background poller runs anyway).
#[tauri::command]
pub async fn poll_now(state: State<'_, AppState>) -> R<()> {
    state.client().await?.poll_once().await?;
    Ok(())
}

/// GUI settings (theme, font, notifications, msgids, nicklist, poll interval).
#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> R<SettingsDto> {
    Ok(state.settings.lock().expect("settings lock").clone())
}

/// Save settings and apply what the native side owns (poll interval, text size)
/// immediately. Returns the stored value (clamped: `SettingsDto::clamp`).
#[tauri::command]
pub async fn set_settings(app: AppHandle, state: State<'_, AppState>, settings: SettingsDto) -> R<SettingsDto> {
    let mut s = settings;
    s.clamp();
    settings::save(&state.config_dir, &s)?;
    *state.settings.lock().expect("settings lock") = s.clone();
    if let Ok(c) = state.client().await {
        c.set_poll_interval(Duration::from_millis(s.poll_ms));
    }
    apply_ui_scale(&app, s.ui_scale);
    Ok(s)
}

/// Text size (`ui_scale`, percent) as webview zoom on the main window: page zoom (WKWebView
/// `pageZoom`, WebView2 `ZoomFactor`, WebKitGTK `zoom-level`), so viewport units and layout
/// stay right. Also called at launch with the saved value (lib.rs).
pub fn apply_ui_scale(app: &AppHandle, percent: u32) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_zoom(f64::from(percent) / 100.0);
    }
}

/// Tell the native side which buffer the main pane shows (null = none / a dialog), so
/// notifications for it are suppressed while the window is focused. Call on every
/// buffer switch. Window focus itself is tracked natively.
#[tauri::command]
pub async fn set_view_state(state: State<'_, AppState>, focused_buffer: Option<BufferRef>) -> R<()> {
    let focused = focused_buffer.as_ref().map(buf).transpose()?;
    let mut att = state.attention.lock().expect("attention lock");
    att.view = ViewState { focused, window_focused: att.view.window_focused };
    Ok(())
}

// ----- servers -----

#[tauri::command]
pub async fn servers(state: State<'_, AppState>) -> R<Vec<ServerDto>> {
    Ok(state.client().await?.servers().await.iter().map(Into::into).collect())
}

/// `/server move`: the same server at a new URL (SPEC §6.7). Returns how many networks moved.
/// `force` lets the key check show the keys to a server too old for the hash probe.
#[tauri::command]
pub async fn move_server(state: State<'_, AppState>, from: String, to: String, force: bool) -> R<usize> {
    Ok(state.client().await?.move_server(&from, &to, force).await?)
}

// ----- networks -----

#[tauri::command]
pub async fn networks(state: State<'_, AppState>) -> R<Vec<NetworkDto>> {
    Ok(state.client().await?.networks().await.iter().map(Into::into).collect())
}

/// `link`: a creation link from the server's owner (`rainshadow-server ticket`); it names
/// the server. Tolerant of pasted, wrapped links like `join_network`. A refused ticket fails
/// with kind `transport` (unknown, already used or expired).
#[tauri::command]
pub async fn create_network(state: State<'_, AppState>, link: String, name: String, nick: String) -> R<String> {
    let link = rainshadow_commands::clean_link(&link);
    let id = state.client().await?.create_network(&link, name.trim(), nick.trim()).await?;
    Ok(network_to_str(&id))
}

/// Returns the `rainshadow://` link. The webview shows it with a Copy button.
#[tauri::command]
pub async fn create_invite(state: State<'_, AppState>, network: String) -> R<String> {
    Ok(state.client().await?.create_invite(network_from_str(&network)?).await?)
}

/// Tolerant of pasted, wrapped links (whitespace and box-drawing characters are stripped).
#[tauri::command]
pub async fn join_network(state: State<'_, AppState>, link: String, nick: String) -> R<()> {
    let link = rainshadow_commands::clean_link(&link);
    state.client().await?.join_network(&link, nick.trim()).await?;
    Ok(())
}

// ----- several devices per person (SPEC §3.2) -----

/// `/device link`: a single-use link (30 minutes) adding another device to my identity.
#[tauri::command]
pub async fn create_device_link(state: State<'_, AppState>, network: String) -> R<String> {
    Ok(state.client().await?.create_device_link(network_from_str(&network)?).await?)
}

/// `/device add <link>`, on the new device. Tolerant of pasted, wrapped links.
#[tauri::command]
pub async fn add_device(state: State<'_, AppState>, link: String) -> R<()> {
    let link = rainshadow_commands::clean_link(&link);
    state.client().await?.add_device(&link).await?;
    Ok(())
}

/// `/device confirm <code>`, on the linking device: admit the new device that shows this
/// code (SPEC §3.2). Returns the network.
#[tauri::command]
pub async fn confirm_device_link(state: State<'_, AppState>, code: String) -> R<String> {
    Ok(network_to_str(&state.client().await?.confirm_device_link(&code).await?))
}

/// Devices waiting on my device links for their confirmation code.
#[tauri::command]
pub async fn device_link_requests(state: State<'_, AppState>) -> R<Vec<DeviceLinkRequestDto>> {
    Ok(state.client().await?.device_link_requests().await.iter().map(Into::into).collect())
}

/// `/recovery skip`: stop suggesting a recovery key on this device (SPEC §3.3).
#[tauri::command]
pub async fn skip_recovery(state: State<'_, AppState>) -> R<()> {
    state.client().await?.skip_recovery().await;
    Ok(())
}

/// `/device list`.
#[tauri::command]
pub async fn devices(state: State<'_, AppState>, network: String) -> R<Vec<DeviceDto>> {
    Ok(state.client().await?.devices(network_from_str(&network)?).await?.iter().map(Into::into).collect())
}

/// `/device remove <name or fingerprint> [--key <recovery key>]`. Where my recovery binding
/// has gating on (SPEC §3.3) the key is needed: without it the call rejects with kind
/// `recovery_key_required` and the UI asks for it.
#[tauri::command]
pub async fn remove_device(
    state: State<'_, AppState>,
    network: String,
    fingerprint: String,
    recovery_key: Option<String>,
) -> R<()> {
    let key = recovery_key.map(Zeroizing::new);
    state
        .client()
        .await?
        .remove_device(network_from_str(&network)?, &fingerprint, key.as_deref().map(|k| k.as_str()))
        .await?;
    Ok(())
}

// ----- account recovery (SPEC §3.3) -----

/// `/recovery status`.
#[tauri::command]
pub async fn recovery_status(state: State<'_, AppState>) -> R<RecoveryStatusDto> {
    Ok((&state.client().await?.recovery_status().await).into())
}

/// `/recovery setup`: make the account's recovery key and return it, to show once. The
/// webview shows it and drops it; nothing stores it.
#[tauri::command]
pub async fn recovery_setup(state: State<'_, AppState>) -> R<String> {
    Ok(state.client().await?.recovery_setup().await?)
}

/// `/recovery rotate`: replace the recovery key (needs the old one); returns the new one.
#[tauri::command]
pub async fn recovery_rotate(state: State<'_, AppState>, old_key: String) -> R<String> {
    let old = Zeroizing::new(old_key);
    Ok(state.client().await?.recovery_rotate(&old).await?)
}

/// `/recovery gating on|off [--key]`.
#[tauri::command]
pub async fn set_recovery_gating(state: State<'_, AppState>, on: bool, recovery_key: Option<String>) -> R<()> {
    let key = recovery_key.map(Zeroizing::new);
    state
        .client()
        .await?
        .set_recovery_gating(on, key.as_deref().map(|k| k.as_str()))
        .await?;
    Ok(())
}

/// `/recovery link <nick>`: a recovery link for a member who lost every device.
#[tauri::command]
pub async fn create_recovery_link(state: State<'_, AppState>, network: String, nick: String) -> R<String> {
    Ok(state.client().await?.create_recovery_link(network_from_str(&network)?, nick.trim()).await?)
}

/// `/network recover <link> <nick> [--key]`, on the new device.
#[tauri::command]
pub async fn recover_network(
    state: State<'_, AppState>,
    link: String,
    nick: String,
    recovery_key: Option<String>,
) -> R<()> {
    let link = rainshadow_commands::clean_link(&link);
    let key = recovery_key.map(Zeroizing::new);
    state
        .client()
        .await?
        .recover_network(&link, key.as_deref().map(|k| k.as_str()), nick.trim())
        .await?;
    Ok(())
}

/// `/recovery forget`: drop the key held in memory since it was typed.
#[tauri::command]
pub async fn forget_recovery_key(state: State<'_, AppState>) -> R<()> {
    state.client().await?.forget_recovery_key().await;
    Ok(())
}

/// `/device name <name>`.
#[tauri::command]
pub async fn set_device_name(state: State<'_, AppState>, name: String) -> R<()> {
    state.client().await?.set_device_name(&name).await?;
    Ok(())
}

/// `/device history [days]`.
#[tauri::command]
pub async fn request_history(state: State<'_, AppState>, buffer: BufferRef, days: u64) -> R<()> {
    state.client().await?.request_history_in(&buf(&buffer)?, days).await?;
    Ok(())
}

/// History owed to or sent to my other devices from this one, this run (SPEC §8.10); kept
/// current by `history_transfer` events. The device link sheet and quitting gate on it.
#[tauri::command]
pub async fn history_transfers(state: State<'_, AppState>) -> R<Vec<HistoryTransferDto>> {
    Ok(state.client().await?.history_transfers().await.iter().map(Into::into).collect())
}

/// Quit for real. The menu's Quit and the window's close button ask the webview first, which
/// warns while history for a new device is still going out, then calls this.
#[tauri::command]
pub async fn quit(app: AppHandle) -> R<()> {
    app.exit(0);
    Ok(())
}

/// `/network leave [--key]`: leave a network and every channel/query in it. Expect
/// `buffer_closed` events, then `network_left`. With recovery gating on and other devices of
/// mine on it (SPEC §3.3), rejects with kind `recovery_key_required` until the key is given.
#[tauri::command]
pub async fn leave_network(state: State<'_, AppState>, network: String, recovery_key: Option<String>) -> R<()> {
    let key = recovery_key.map(Zeroizing::new);
    state
        .client()
        .await?
        .leave_network(network_from_str(&network)?, key.as_deref().map(|k| k.as_str()))
        .await?;
    Ok(())
}

/// Network joins still waiting for the inviter (`/network pending`).
#[tauri::command]
pub async fn pending_joins(state: State<'_, AppState>) -> R<Vec<PendingJoinDto>> {
    Ok(state.client().await?.pending_joins().await.iter().map(Into::into).collect())
}

/// `/network cancel <id>`.
#[tauri::command]
pub async fn cancel_join(state: State<'_, AppState>, id: String) -> R<()> {
    state.client().await?.cancel_join(&id).await?;
    Ok(())
}

/// Invites I created on a network (`/network invites`).
#[tauri::command]
pub async fn invites(state: State<'_, AppState>, network: String) -> R<Vec<InviteDto>> {
    Ok(state
        .client()
        .await?
        .invites(network_from_str(&network)?)
        .await?
        .iter()
        .map(Into::into)
        .collect())
}

/// `/network revoke <id>`: stop admitting joins on an unused invite.
#[tauri::command]
pub async fn revoke_invite(state: State<'_, AppState>, network: String, id: String) -> R<()> {
    state.client().await?.revoke_invite(network_from_str(&network)?, &id).await?;
    Ok(())
}

/// `/network kick <nick> [reason]`: remove someone from the whole network (ops only).
#[tauri::command]
pub async fn kick_from_network(
    state: State<'_, AppState>,
    network: String,
    nick: String,
    reason: Option<String>,
) -> R<()> {
    state
        .client()
        .await?
        .kick_from_network(network_from_str(&network)?, &nick, reason.as_deref())
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn set_nick(state: State<'_, AppState>, network: String, nick: String) -> R<()> {
    state.client().await?.set_nick(network_from_str(&network)?, &nick).await?;
    Ok(())
}

#[tauri::command]
pub async fn set_op(state: State<'_, AppState>, network: String, nick: String, grant: bool) -> R<()> {
    state.client().await?.set_op(network_from_str(&network)?, &nick, grant).await?;
    Ok(())
}

// ----- channels -----

#[tauri::command]
pub async fn list_channels(state: State<'_, AppState>, network: String) -> R<Vec<ChannelDto>> {
    Ok(state
        .client()
        .await?
        .list_channels(network_from_str(&network)?)
        .await?
        .iter()
        .map(Into::into)
        .collect())
}

#[tauri::command]
pub async fn create_channel(
    state: State<'_, AppState>,
    network: String,
    name: String,
    closed: bool,
) -> R<BufferRef> {
    let b = state
        .client()
        .await?
        .create_channel(network_from_str(&network)?, &name, closed)
        .await?;
    Ok((&b).into())
}

/// Bare `#name` joins (or switches to) the open channel; `#name~tag` switches to mine.
#[tauri::command]
pub async fn join_channel(state: State<'_, AppState>, network: String, name: String) -> R<BufferRef> {
    let b = state.client().await?.join_channel(network_from_str(&network)?, &name).await?;
    Ok((&b).into())
}

/// Typed `#name` / `#name~tag` → one of my channels (`ambiguous_channel` lists candidates).
#[tauri::command]
pub async fn resolve_channel(state: State<'_, AppState>, network: String, input: String) -> R<BufferRef> {
    let b = state.client().await?.resolve_channel(network_from_str(&network)?, &input).await?;
    Ok((&b).into())
}

#[tauri::command]
pub async fn invite(state: State<'_, AppState>, channel: BufferRef, nick: String) -> R<()> {
    state.client().await?.invite(&buf(&channel)?, &nick).await?;
    Ok(())
}

/// `/kick <nick> [#chan] [reason]`: network ops or the channel's creator only.
#[tauri::command]
pub async fn kick(state: State<'_, AppState>, channel: BufferRef, nick: String, reason: Option<String>) -> R<()> {
    state.client().await?.kick(&buf(&channel)?, &nick, reason.as_deref()).await?;
    Ok(())
}

#[tauri::command]
pub async fn part(state: State<'_, AppState>, buffer: BufferRef, reason: Option<String>) -> R<()> {
    state.client().await?.part(&buf(&buffer)?, reason.as_deref()).await?;
    Ok(())
}

#[tauri::command]
pub async fn set_topic(state: State<'_, AppState>, channel: BufferRef, topic: String) -> R<()> {
    state.client().await?.set_topic(&buf(&channel)?, &topic).await?;
    Ok(())
}

/// `/rename #new`: rename a listed channel (its creator or a network op). Returns the same
/// buffer (a channel is its group); a `buffer_renamed` event with the new title follows.
#[tauri::command]
pub async fn rename_channel(state: State<'_, AppState>, channel: BufferRef, new_name: String) -> R<BufferRef> {
    let b = state.client().await?.rename_channel(&buf(&channel)?, &new_name).await?;
    Ok((&b).into())
}

/// `/mode invite|open`: make a listed channel invite-only, or open to self-join again.
#[tauri::command]
pub async fn set_channel_invite_only(state: State<'_, AppState>, channel: BufferRef, invite_only: bool) -> R<()> {
    state.client().await?.set_channel_invite_only(&buf(&channel)?, invite_only).await?;
    Ok(())
}

/// `/hook add <name>`: a webhook posting into this channel (SPEC §8.12). Returns the hook
/// link: a bearer capability for whatever will post, shown in a sheet, never put anywhere
/// unasked.
#[tauri::command]
pub async fn hook_add(state: State<'_, AppState>, channel: BufferRef, name: String) -> R<String> {
    Ok(state.client().await?.hook_add(&buf(&channel)?, &name).await?)
}

/// `/hook list`: this channel's webhooks.
#[tauri::command]
pub async fn hooks(state: State<'_, AppState>, channel: BufferRef) -> R<Vec<HookDto>> {
    Ok(state.client().await?.hooks(&buf(&channel)?).await?.iter().map(HookDto::from).collect())
}

/// `/hook link <name>`: the link again (only on the device that made the hook).
#[tauri::command]
pub async fn hook_link(state: State<'_, AppState>, channel: BufferRef, name: String) -> R<String> {
    Ok(state.client().await?.hook_link(&buf(&channel)?, &name).await?)
}

/// `/hook remove <name>`: revoke a webhook (its maker, the channel's creator or an op).
#[tauri::command]
pub async fn hook_remove(state: State<'_, AppState>, channel: BufferRef, name: String) -> R<()> {
    state.client().await?.hook_remove(&buf(&channel)?, &name).await?;
    Ok(())
}

/// `/group <name>` / `/ungroup`: file a listed channel under a sidebar group (`None` or
/// empty = ungroup).
#[tauri::command]
pub async fn set_channel_group(state: State<'_, AppState>, channel: BufferRef, group: Option<String>) -> R<()> {
    state.client().await?.set_channel_group(&buf(&channel)?, group.as_deref()).await?;
    Ok(())
}

// ----- my sidebar layout (SPEC §8.10): private, synced to my other devices -----

#[tauri::command]
pub async fn move_channel(state: State<'_, AppState>, channel: BufferRef, section: String, before: Option<BufferRef>) -> R<()> {
    let before = before.as_ref().map(buf).transpose()?;
    state.client().await?.move_channel(&buf(&channel)?, &section, before.as_ref()).await?;
    Ok(())
}

#[tauri::command]
pub async fn step_channel(state: State<'_, AppState>, channel: BufferRef, up: bool) -> R<()> {
    state.client().await?.step_channel(&buf(&channel)?, up).await?;
    Ok(())
}

#[tauri::command]
pub async fn move_section(state: State<'_, AppState>, network: String, name: String, before: Option<String>) -> R<()> {
    state.client().await?.move_section(network_from_str(&network)?, &name, before.as_deref()).await?;
    Ok(())
}

#[tauri::command]
pub async fn step_section(state: State<'_, AppState>, network: String, name: String, up: bool) -> R<()> {
    state.client().await?.step_section(network_from_str(&network)?, &name, up).await?;
    Ok(())
}

#[tauri::command]
pub async fn rename_section(state: State<'_, AppState>, network: String, from: String, to: String) -> R<()> {
    state.client().await?.rename_section(network_from_str(&network)?, &from, &to).await?;
    Ok(())
}

#[tauri::command]
pub async fn reset_layout(state: State<'_, AppState>, network: String) -> R<()> {
    state.client().await?.reset_layout(network_from_str(&network)?).await?;
    Ok(())
}

#[tauri::command]
pub async fn move_network(state: State<'_, AppState>, network: String, before: Option<String>) -> R<()> {
    let before = before.as_deref().map(network_from_str).transpose()?;
    state.client().await?.move_network(network_from_str(&network)?, before).await?;
    Ok(())
}

#[tauri::command]
pub async fn step_network(state: State<'_, AppState>, network: String, up: bool) -> R<()> {
    state.client().await?.step_network(network_from_str(&network)?, up).await?;
    Ok(())
}

// ----- queries -----

#[tauri::command]
pub async fn open_query(state: State<'_, AppState>, network: String, nick: String) -> R<BufferRef> {
    let b = state.client().await?.open_query(network_from_str(&network)?, &nick).await?;
    Ok((&b).into())
}

// ----- messages -----

/// `reply_to`: full 64-hex msgid (resolve prefixes with `resolve_msgid` first).
#[tauri::command]
pub async fn send(
    state: State<'_, AppState>,
    buffer: BufferRef,
    text: String,
    reply_to: Option<String>,
) -> R<String> {
    let reply_to = reply_to.as_deref().map(msgid_from_str).transpose()?;
    Ok(state.client().await?.send(&buf(&buffer)?, &text, reply_to).await?.to_hex())
}

// ----- files (SPEC §8.8) -----

/// What `send_file` takes besides the bytes: sent as the `x-rainshadow-file` header,
/// percent-encoded JSON (headers are ASCII; names and captions aren't).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendFileMeta {
    buffer: BufferRef,
    name: String,
    caption: String,
    reply_to: Option<String>,
}

pub const FILE_META_HEADER: &str = "x-rainshadow-file";

/// Share a file. The webview reads it (picker, drop, paste) and sends the bytes as the raw
/// request body: JS never names a path, so it can't make the app read files on its own.
#[tauri::command]
pub async fn send_file(state: State<'_, AppState>, request: tauri::ipc::Request<'_>) -> R<String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(ErrorDto::invalid("send_file wants the file as a raw body"));
    };
    let meta = request
        .headers()
        .get(FILE_META_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(percent_decode)
        .and_then(|s| serde_json::from_str::<SendFileMeta>(&s).ok())
        .ok_or_else(|| ErrorDto::invalid("send_file: missing or bad file metadata"))?;
    let reply_to = meta.reply_to.as_deref().map(msgid_from_str).transpose()?;
    let id = state
        .client()
        .await?
        .send_file_bytes(&buf(&meta.buffer)?, &meta.name, bytes.clone(), &meta.caption, reply_to)
        .await?;
    Ok(id.to_hex())
}

// ----- avatars (SPEC §8.14) -----

/// Set my picture on every network. The webview sends the picked file's bytes as the raw
/// body (as for `send_file`); the core shrinks them to a small square.
#[tauri::command]
pub async fn set_avatar(state: State<'_, AppState>, request: tauri::ipc::Request<'_>) -> R<()> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(ErrorDto::invalid("set_avatar wants the picture as a raw body"));
    };
    state.client().await?.set_avatar(Some(bytes.clone())).await?;
    Ok(())
}

/// Back to the default picture, on every network.
#[tauri::command]
pub async fn clear_avatar(state: State<'_, AppState>) -> R<()> {
    state.client().await?.set_avatar(None).await?;
    Ok(())
}

/// My picture's ID, if I set one.
#[tauri::command]
pub async fn my_avatar(state: State<'_, AppState>) -> R<Option<String>> {
    Ok(state.client().await?.my_avatar().await)
}

/// A picture's bytes by its ID (`MemberDto::avatar`): PNG, JPEG or WebP, checked on arrival.
#[tauri::command]
pub async fn avatar_image(state: State<'_, AppState>, id: String) -> R<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(state.client().await?.avatar_image(&id).await?))
}

/// The bytes of an image on a line, for showing it inline: only if they really are a
/// PNG/JPEG/GIF/WebP (sniffed, whatever the sender claimed) of at most `PREVIEW_MAX`.
/// Downloads it (and keeps it locally) if needed. Errors with kind `not_image` otherwise.
#[tauri::command]
pub async fn file_preview(
    state: State<'_, AppState>,
    buffer: BufferRef,
    id: String,
) -> R<tauri::ipc::Response> {
    let b = buf(&buffer)?;
    let id = msgid_from_str(&id)?;
    let client = state.client().await?;
    let info = client.file_info(&b, id).await?;
    let not_image = || ErrorDto { kind: "not_image".into(), message: "not an image that can be shown inline".into() };
    if info.size > PREVIEW_MAX {
        return Err(not_image());
    }
    let bytes = client.fetch_file(&b, id).await?;
    if rainshadow_core::files::sniff_image(&bytes).is_none() {
        return Err(not_image());
    }
    Ok(tauri::ipc::Response::new(bytes))
}

/// The bytes of an audio file on a line, for the card's player: only if they really are
/// MP3/AAC/M4A/Ogg/WAV/FLAC (sniffed, whatever the sender claimed). Fetched when the user
/// presses play, never on render. Errors with kind `not_media` otherwise.
#[tauri::command]
pub async fn file_media(
    state: State<'_, AppState>,
    buffer: BufferRef,
    id: String,
) -> R<tauri::ipc::Response> {
    let b = buf(&buffer)?;
    let id = msgid_from_str(&id)?;
    let client = state.client().await?;
    let bytes = client.fetch_file(&b, id).await?;
    if rainshadow_core::files::sniff_audio(&bytes).is_none() {
        return Err(ErrorDto { kind: "not_media".into(), message: "not audio that can be played here".into() });
    }
    Ok(tauri::ipc::Response::new(bytes))
}

/// The bytes of a PDF on a line, for the card's page preview (rendered by pdf.js in the
/// webview, scripting and forms off): only if they start `%PDF-` and are at most
/// `PREVIEW_MAX`. Errors with kind `not_pdf` otherwise.
#[tauri::command]
pub async fn file_pdf(state: State<'_, AppState>, buffer: BufferRef, id: String) -> R<tauri::ipc::Response> {
    let b = buf(&buffer)?;
    let id = msgid_from_str(&id)?;
    let client = state.client().await?;
    let info = client.file_info(&b, id).await?;
    let not_pdf = || ErrorDto { kind: "not_pdf".into(), message: "not a PDF that can be previewed".into() };
    if info.size > PREVIEW_MAX {
        return Err(not_pdf());
    }
    let bytes = client.fetch_file(&b, id).await?;
    if !rainshadow_core::files::sniff_pdf(&bytes) {
        return Err(not_pdf());
    }
    Ok(tauri::ipc::Response::new(bytes))
}

/// Save the file on a line to the Downloads folder under its own name (never overwriting:
/// `name (1).ext`…). Returns the path written; `reveal_file` can show it in the file manager.
#[tauri::command]
pub async fn save_file(app: AppHandle, state: State<'_, AppState>, buffer: BufferRef, id: String) -> R<String> {
    let dir = app
        .path()
        .download_dir()
        .map_err(|e| ErrorDto { kind: "io".into(), message: format!("no Downloads folder: {e}") })?;
    let path = state
        .client()
        .await?
        .save_file(&buf(&buffer)?, msgid_from_str(&id)?, &dir)
        .await?;
    state.saved_files.lock().expect("saved files lock").insert(path.clone());
    Ok(path.display().to_string())
}

/// Show a file `save_file` wrote in the file manager (selected: Finder's reveal, Explorer's
/// `/select`). Other paths are refused.
#[tauri::command]
pub async fn reveal_file(state: State<'_, AppState>, path: String) -> R<()> {
    let p = PathBuf::from(&path);
    if !state.saved_files.lock().expect("saved files lock").contains(&p) {
        return Err(ErrorDto::invalid("only files saved from rainshadow can be shown"));
    }
    tauri_plugin_opener::reveal_item_in_dir(&p)
        .map_err(|e| ErrorDto { kind: "io".into(), message: format!("showing {path}: {e}") })
}

/// Open a file `save_file` wrote with its default app (the platform's opener: `open`,
/// ShellExecute, xdg-open). Other paths are refused, and so is anything but documents,
/// pictures, audio and video (`OPENABLE_EXTS`, as the TUI's `o`): a file from someone else
/// never runs. Showing it in the file manager still works for those.
#[tauri::command]
pub async fn open_file(state: State<'_, AppState>, path: String) -> R<()> {
    let p = PathBuf::from(&path);
    if !state.saved_files.lock().expect("saved files lock").contains(&p) {
        return Err(ErrorDto::invalid("only files saved from rainshadow can be opened"));
    }
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if !crate::dto::openable_name(name) || !p.is_file() {
        return Err(ErrorDto {
            kind: "not_permitted".into(),
            message: format!(
                "not opened: rainshadow only opens documents, pictures, audio and video from others; it's saved, use Show in {}",
                file_manager()
            ),
        });
    }
    tauri_plugin_opener::open_path(&p, None::<&str>)
        .map_err(|e| ErrorDto { kind: "io".into(), message: format!("opening {path}: {e}") })
}

/// Open a link from a message in the default browser (the platform's opener, as
/// [`open_file`]). Only `http` and `https` (`dto::web_link`): no `file:`, no custom schemes,
/// nothing that could run a program or hand a URL to another app. rainshadow itself still
/// never fetches a link; the browser does, when the reader clicks.
#[tauri::command]
pub async fn open_link(url: String) -> R<()> {
    if !crate::dto::web_link(&url) {
        return Err(ErrorDto::invalid("only http and https links are opened"));
    }
    tauri_plugin_opener::open_url(&url, None::<&str>)
        .map_err(|e| ErrorDto { kind: "io".into(), message: format!("opening the link: {e}") })
}

/// `%XX` decoding (UTF-8), for the file metadata header.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[tauri::command]
pub async fn send_action(
    state: State<'_, AppState>,
    buffer: BufferRef,
    text: String,
    reply_to: Option<String>,
) -> R<String> {
    let reply_to = reply_to.as_deref().map(msgid_from_str).transpose()?;
    Ok(state.client().await?.send_action(&buf(&buffer)?, &text, reply_to).await?.to_hex())
}

#[tauri::command]
pub async fn edit(state: State<'_, AppState>, buffer: BufferRef, target: String, text: String) -> R<()> {
    state.client().await?.edit(&buf(&buffer)?, msgid_from_str(&target)?, &text).await?;
    Ok(())
}

#[tauri::command]
pub async fn react(
    state: State<'_, AppState>,
    buffer: BufferRef,
    target: String,
    emoji: String,
    remove: bool,
) -> R<()> {
    state
        .client()
        .await?
        .react(&buf(&buffer)?, msgid_from_str(&target)?, &emoji, remove)
        .await?;
    Ok(())
}

// ----- local state -----

#[tauri::command]
pub async fn buffers(state: State<'_, AppState>) -> R<Vec<BufferDto>> {
    Ok(state.client().await?.buffers().await.iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn mark_read(state: State<'_, AppState>, buffer: BufferRef) -> R<()> {
    state.client().await?.mark_read(&buf(&buffer)?).await;
    Ok(())
}

/// "Mark unread from here": `from` and every later line become unread again.
#[tauri::command]
pub async fn mark_unread(state: State<'_, AppState>, buffer: BufferRef, from: String) -> R<()> {
    state.client().await?.mark_unread(&buf(&buffer)?, msgid_from_str(&from)?).await?;
    Ok(())
}

// ----- offline handling -----

/// Messages queued while their server is unreachable, oldest first.
#[tauri::command]
pub async fn outbox(state: State<'_, AppState>) -> R<Vec<PendingDto>> {
    Ok(state.client().await?.outbox().await.iter().map(Into::into).collect())
}

/// Reachability of every configured server (offline banner: retry timing, queued counts).
#[tauri::command]
pub async fn connectivity(state: State<'_, AppState>) -> R<Vec<ConnectivityDto>> {
    Ok(state.client().await?.connectivity().await.iter().map(Into::into).collect())
}

/// "Retry now": probe offline servers immediately and flush the outbox if they're back.
#[tauri::command]
pub async fn retry_now(state: State<'_, AppState>) -> R<()> {
    state.client().await?.retry_now().await;
    Ok(())
}

/// Drop a queued or failed message for good (`line_removed` follows).
#[tauri::command]
pub async fn discard_pending(state: State<'_, AppState>, id: String) -> R<()> {
    state.client().await?.discard_pending(msgid_from_str(&id)?).await?;
    Ok(())
}

/// Put a failed message back in the outbox: same id and place, pending again.
#[tauri::command]
pub async fn retry_pending(state: State<'_, AppState>, id: String) -> R<()> {
    state.client().await?.retry_pending(msgid_from_str(&id)?).await?;
    Ok(())
}

#[tauri::command]
pub async fn names(state: State<'_, AppState>, buffer: BufferRef) -> R<Vec<MemberDto>> {
    Ok(state.client().await?.names(&buf(&buffer)?).await?.iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn whois(state: State<'_, AppState>, network: String, nick: String) -> R<MemberDto> {
    Ok((&state.client().await?.whois(network_from_str(&network)?, &nick).await?).into())
}

#[tauri::command]
pub async fn history(state: State<'_, AppState>, buffer: BufferRef, limit: usize) -> R<Vec<ChatLineDto>> {
    Ok(state
        .client()
        .await?
        .history(&buf(&buffer)?, limit)
        .await?
        .iter()
        .map(Into::into)
        .collect())
}

/// Scrollback paging: up to `limit` lines older than `before` (a line's `seq` or a previous
/// page's `before`); `null` = newest page. Oldest first.
#[tauri::command]
pub async fn history_before(
    state: State<'_, AppState>,
    buffer: BufferRef,
    before: Option<u64>,
    limit: usize,
) -> R<HistoryPageDto> {
    Ok((&state.client().await?.history_before(&buf(&buffer)?, before, limit).await?).into())
}

/// Case-insensitive substring search over local history, in one buffer or all (`null`).
/// Newest match first.
#[tauri::command]
pub async fn search(
    state: State<'_, AppState>,
    query: String,
    buffer: Option<BufferRef>,
    limit: usize,
) -> R<Vec<ChatLineDto>> {
    let b = buffer.as_ref().map(buf).transpose()?;
    Ok(state
        .client()
        .await?
        .search(&query, b.as_ref(), limit)
        .await?
        .iter()
        .map(Into::into)
        .collect())
}

#[tauri::command]
pub async fn thread(state: State<'_, AppState>, buffer: BufferRef, root: String) -> R<Vec<ChatLineDto>> {
    Ok(state
        .client()
        .await?
        .thread(&buf(&buffer)?, msgid_from_str(&root)?)
        .await?
        .iter()
        .map(Into::into)
        .collect())
}

/// Resolve a hex prefix (≥ 4 chars) to a full msgid.
#[tauri::command]
pub async fn resolve_msgid(state: State<'_, AppState>, buffer: BufferRef, prefix: String) -> R<String> {
    Ok(state.client().await?.resolve_msgid(&buf(&buffer)?, &prefix).await?.to_hex())
}

// ----- phase R (REDESIGN §11): local only, nothing is sent -----

/// What's new in a buffer since `sinceSeq` (null = its read position), with at most `limit`
/// of the newest lines. Marks nothing read.
#[tauri::command]
pub async fn since(
    state: State<'_, AppState>,
    buffer: BufferRef,
    since_seq: Option<u64>,
    limit: usize,
) -> R<BufferCatchUpDto> {
    Ok((&state.client().await?.since(&buf(&buffer)?, since_seq, limit).await?).into())
}

/// Catch-up and the sidebar's For you: every buffer with something new (up to `limit` lines
/// each) and every unseen for-you line with its reason.
#[tauri::command]
pub async fn catch_up(state: State<'_, AppState>, limit: usize) -> R<CatchUpDto> {
    Ok((&state.client().await?.catch_up(limit).await).into())
}

/// `/done [network]` and "Mark all read": every buffer and followed thread in one network
/// (null = everywhere). `buffer_updated` / `thread_updated` follow.
#[tauri::command]
pub async fn mark_all_read(state: State<'_, AppState>, network: Option<String>) -> R<()> {
    let n = network.as_deref().map(network_from_str).transpose()?;
    state.client().await?.mark_all_read(n).await;
    Ok(())
}

/// `/follow`: follow the thread `msg` is in (any line of it).
#[tauri::command]
pub async fn follow_thread(state: State<'_, AppState>, buffer: BufferRef, msg: String) -> R<ThreadSummaryDto> {
    Ok((&state.client().await?.follow_thread(&buf(&buffer)?, msgid_from_str(&msg)?).await?).into())
}

/// `/unfollow` (also stops auto-follow of that thread).
#[tauri::command]
pub async fn unfollow_thread(state: State<'_, AppState>, buffer: BufferRef, msg: String) -> R<ThreadSummaryDto> {
    Ok((&state.client().await?.unfollow_thread(&buf(&buffer)?, msgid_from_str(&msg)?).await?).into())
}

/// The thread panel shows its replies: they're seen.
#[tauri::command]
pub async fn mark_thread_read(state: State<'_, AppState>, buffer: BufferRef, msg: String) -> R<()> {
    state.client().await?.mark_thread_read(&buf(&buffer)?, msgid_from_str(&msg)?).await?;
    Ok(())
}

/// Every thread in a buffer (roots with replies, or followed), oldest root first.
#[tauri::command]
pub async fn thread_summaries(state: State<'_, AppState>, buffer: BufferRef) -> R<Vec<ThreadSummaryDto>> {
    Ok(state.client().await?.thread_summaries(&buf(&buffer)?).await?.iter().map(Into::into).collect())
}

/// One thread, by any of its lines.
#[tauri::command]
pub async fn thread_summary(state: State<'_, AppState>, buffer: BufferRef, msg: String) -> R<ThreadSummaryDto> {
    Ok((&state.client().await?.thread_summary(&buf(&buffer)?, msgid_from_str(&msg)?).await?).into())
}

/// Threads I follow, everywhere, newest reply first.
#[tauri::command]
pub async fn followed_threads(state: State<'_, AppState>) -> R<Vec<ThreadSummaryDto>> {
    Ok(state.client().await?.followed_threads().await.iter().map(Into::into).collect())
}

/// `/notify all|you|quiet`. `buffer_updated` follows.
#[tauri::command]
pub async fn set_notify(state: State<'_, AppState>, buffer: BufferRef, level: NotifyLevelDto) -> R<()> {
    state.client().await?.set_notify(&buf(&buffer)?, level.into()).await?;
    Ok(())
}

/// `/highlight add <word>`. Returns the network's list.
#[tauri::command]
pub async fn add_highlight(state: State<'_, AppState>, network: String, word: String) -> R<Vec<String>> {
    Ok(state.client().await?.add_highlight(network_from_str(&network)?, &word).await?)
}

/// `/highlight del <word>`. Returns the network's list.
#[tauri::command]
pub async fn remove_highlight(state: State<'_, AppState>, network: String, word: String) -> R<Vec<String>> {
    Ok(state.client().await?.remove_highlight(network_from_str(&network)?, &word).await?)
}

/// `/highlight list`.
#[tauri::command]
pub async fn highlights(state: State<'_, AppState>, network: String) -> R<Vec<String>> {
    Ok(state.client().await?.highlights(network_from_str(&network)?).await?)
}

/// `/verify <nick>`: I compared their fingerprint with them (local only). Returns them.
#[tauri::command]
pub async fn mark_compared(state: State<'_, AppState>, network: String, nick: String) -> R<MemberDto> {
    Ok((&state.client().await?.mark_compared(network_from_str(&network)?, &nick).await?).into())
}

/// `/unverify <nick>`.
#[tauri::command]
pub async fn unmark_compared(state: State<'_, AppState>, network: String, nick: String) -> R<()> {
    state.client().await?.unmark_compared(network_from_str(&network)?, &nick).await?;
    Ok(())
}

/// My compared marks on a network.
#[tauri::command]
pub async fn compared_marks(state: State<'_, AppState>, network: String) -> R<Vec<ComparedMarkDto>> {
    Ok(state.client().await?.compared_marks(network_from_str(&network)?).await?.iter().map(Into::into).collect())
}

/// `/network invite [note]`: `create_invite` with a local note saying who it's for.
#[tauri::command]
pub async fn create_invite_with_note(state: State<'_, AppState>, network: String, note: Option<String>) -> R<String> {
    Ok(state.client().await?.create_invite_with_note(network_from_str(&network)?, note.as_deref()).await?)
}

/// Change or clear (null / empty) an invite's note.
#[tauri::command]
pub async fn set_invite_note(state: State<'_, AppState>, network: String, id: String, note: Option<String>) -> R<()> {
    state.client().await?.set_invite_note(network_from_str(&network)?, &id, note.as_deref()).await?;
    Ok(())
}

/// `/why <msgid>`: the path a line took, from local knowledge.
#[tauri::command]
pub async fn message_path(state: State<'_, AppState>, buffer: BufferRef, id: String) -> R<MessagePathDto> {
    Ok((&state.client().await?.message_path(&buf(&buffer)?, msgid_from_str(&id)?).await?).into())
}

// ----- dev mode (SPEC §10.1) -----

/// IDs, generations, epochs, mailboxes and fingerprints of one network. No secrets.
#[tauri::command]
pub async fn dev_info(state: State<'_, AppState>, network: String) -> R<DevNetworkDto> {
    Ok((&state.client().await?.dev_info(network_from_str(&network)?).await?).into())
}

/// Ask the server whether the network's current write key may still write.
#[tauri::command]
pub async fn dev_check_key(state: State<'_, AppState>, network: String) -> R<KeyStatusDto> {
    Ok((&state.client().await?.dev_check_key(network_from_str(&network)?).await?).into())
}

/// Every command, for `tauri::Builder::invoke_handler`.
#[macro_export]
macro_rules! bridge_handlers {
    () => {
        tauri::generate_handler![
            $crate::bridge::app_info,
            $crate::update::update_status,
            $crate::update::check_for_updates,
            $crate::update::open_update,
            $crate::bridge::retry_startup,
            $crate::bridge::unlock,
            $crate::bridge::unlock_touch_id,
            $crate::bridge::setup_encryption,
            $crate::bridge::skip_encryption,
            $crate::bridge::encryption_status,
            $crate::bridge::enable_encryption,
            $crate::bridge::change_passcode,
            $crate::bridge::disable_encryption,
            $crate::bridge::set_touch_id,
            $crate::bridge::parse_command,
            $crate::bridge::command_help,
            $crate::bridge::command_effect,
            $crate::bridge::poll_now,
            $crate::bridge::get_settings,
            $crate::bridge::set_settings,
            $crate::bridge::set_view_state,
            $crate::bridge::reveal_data_dir,
            $crate::bridge::copy_secret,
            $crate::e2e::e2e_report,
            $crate::bridge::use_data_dir,
            $crate::bridge::servers,
            $crate::bridge::move_server,
            $crate::bridge::networks,
            $crate::bridge::create_network,
            $crate::bridge::create_invite,
            $crate::bridge::join_network,
            $crate::bridge::leave_network,
            $crate::bridge::pending_joins,
            $crate::bridge::cancel_join,
            $crate::bridge::invites,
            $crate::bridge::revoke_invite,
            $crate::bridge::kick_from_network,
            $crate::bridge::set_nick,
            $crate::bridge::set_op,
            $crate::bridge::list_channels,
            $crate::bridge::create_channel,
            $crate::bridge::join_channel,
            $crate::bridge::resolve_channel,
            $crate::bridge::invite,
            $crate::bridge::kick,
            $crate::bridge::part,
            $crate::bridge::set_topic,
            $crate::bridge::rename_channel,
            $crate::bridge::set_channel_invite_only,
            $crate::bridge::set_channel_group,
            $crate::bridge::move_channel,
            $crate::bridge::step_channel,
            $crate::bridge::move_section,
            $crate::bridge::step_section,
            $crate::bridge::rename_section,
            $crate::bridge::reset_layout,
            $crate::bridge::move_network,
            $crate::bridge::step_network,
            $crate::bridge::hook_add,
            $crate::bridge::hooks,
            $crate::bridge::hook_link,
            $crate::bridge::hook_remove,
            $crate::bridge::open_query,
            $crate::bridge::send,
            $crate::bridge::send_action,
            $crate::bridge::send_file,
            $crate::bridge::set_avatar,
            $crate::bridge::clear_avatar,
            $crate::bridge::my_avatar,
            $crate::bridge::avatar_image,
            $crate::bridge::file_preview,
            $crate::bridge::save_file,
            $crate::bridge::reveal_file,
            $crate::bridge::file_media,
            $crate::bridge::file_pdf,
            $crate::bridge::open_file,
            $crate::bridge::open_link,
            $crate::bridge::edit,
            $crate::bridge::react,
            $crate::bridge::buffers,
            $crate::bridge::mark_read,
            $crate::bridge::mark_unread,
            $crate::bridge::outbox,
            $crate::bridge::connectivity,
            $crate::bridge::retry_now,
            $crate::bridge::discard_pending,
            $crate::bridge::retry_pending,
            $crate::bridge::names,
            $crate::bridge::whois,
            $crate::bridge::history,
            $crate::bridge::history_before,
            $crate::bridge::search,
            $crate::bridge::thread,
            $crate::bridge::resolve_msgid,
            $crate::bridge::since,
            $crate::bridge::catch_up,
            $crate::bridge::mark_all_read,
            $crate::bridge::follow_thread,
            $crate::bridge::unfollow_thread,
            $crate::bridge::mark_thread_read,
            $crate::bridge::thread_summaries,
            $crate::bridge::thread_summary,
            $crate::bridge::followed_threads,
            $crate::bridge::set_notify,
            $crate::bridge::add_highlight,
            $crate::bridge::remove_highlight,
            $crate::bridge::highlights,
            $crate::bridge::mark_compared,
            $crate::bridge::unmark_compared,
            $crate::bridge::compared_marks,
            $crate::bridge::create_invite_with_note,
            $crate::bridge::create_device_link,
            $crate::bridge::add_device,
            $crate::bridge::confirm_device_link,
            $crate::bridge::device_link_requests,
            $crate::bridge::skip_recovery,
            $crate::bridge::devices,
            $crate::bridge::remove_device,
            $crate::bridge::recovery_status,
            $crate::bridge::recovery_setup,
            $crate::bridge::recovery_rotate,
            $crate::bridge::set_recovery_gating,
            $crate::bridge::create_recovery_link,
            $crate::bridge::recover_network,
            $crate::bridge::forget_recovery_key,
            $crate::bridge::set_device_name,
            $crate::bridge::request_history,
            $crate::bridge::history_transfers,
            $crate::bridge::quit,
            $crate::bridge::set_invite_note,
            $crate::bridge::message_path,
            $crate::bridge::dev_info,
            $crate::bridge::dev_check_key,
        ]
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Continue without encryption" must stick: once the core has opened a new dir in
    /// plaintext it is no longer new, so the setup screen doesn't come back on next launch.
    #[tokio::test]
    async fn opening_a_new_dir_in_plaintext_makes_it_not_new() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("data");
        assert!(atrest::is_new(&dir).unwrap());
        let client = Client::open(ClientConfig::new(dir.clone())).await.unwrap();
        let _ = client.shutdown().await;
        drop(client);
        assert!(!atrest::is_new(&dir).unwrap());
        assert_eq!(atrest::inspect(&dir).unwrap(), AtRest::Plaintext);
    }

    /// The setup screen's default: a new dir encrypted from the first byte, which the core
    /// then opens with that key (and which is locked, not new, next time).
    #[tokio::test]
    async fn new_dir_created_encrypted_opens_with_its_key() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("data");
        assert!(atrest::check_new_passcode("short").is_err());
        let key = atrest::create_encrypted(&dir, "long enough pass", atrest::KdfParams::INSECURE_TEST).unwrap();
        assert!(atrest::inspect(&dir).unwrap().is_encrypted());
        assert!(!atrest::is_new(&dir).unwrap());
        let mut cfg = ClientConfig::new(dir.clone());
        cfg.data_key = Some(key);
        let client = Client::open(cfg).await.unwrap();
        let _ = client.shutdown().await;
        drop(client);
        assert!(Client::open(ClientConfig::new(dir)).await.is_err());
    }

    /// The Dev panel's data for a real network, through the same mapping and serialization
    /// as `dev_info`.
    #[tokio::test]
    async fn dev_info_for_a_real_network_serializes() {
        use rainshadow_core::transport::{MemTransport, Transport};
        use std::sync::Arc;
        let d = tempfile::tempdir().unwrap();
        let t = Arc::new(MemTransport::new());
        let link = t.creation_link("http://mem.test:7878");
        let shared: Arc<dyn Transport> = t;
        let mut cfg = ClientConfig::new(d.path().join("data"));
        cfg.transport_factory = Some(Arc::new(move |_url: &str| shared.clone()));
        let client = Client::open(cfg).await.unwrap();
        let net = client.create_network(&link, "jpod", "orca").await.unwrap();
        client.create_channel(net, "#general", false).await.unwrap();
        let info = client.dev_info(net).await.unwrap();
        let dto = DevNetworkDto::from(&info);
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["name"], "jpod");
        assert!(!dto.members.is_empty());
        assert!(dto.groups.iter().any(|g| g.title == "#general"));
        let _ = client.shutdown().await;
    }
}
