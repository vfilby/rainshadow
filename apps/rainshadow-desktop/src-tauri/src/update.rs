//! "Is there a newer rainshadow?" (rainshadow_core::update asks GitHub). Every build on main
//! is a release, so this compares this build's version (crates/rainshadow-version) with the
//! latest release's.
//!
//! * Release builds check 15 s after launch and every 6 hours while Settings → Check for
//!   updates is on (debug builds only with `RAINSHADOW_UPDATE_URL`, so dev builds don't nag).
//! * A newer release emits [`AppEventDto::UpdateAvailable`] (the UI shows a banner) and, once
//!   per version and only if notifications are on, a macOS notification. The version already
//!   notified is kept in `update-notified` in the app config dir.
//! * rainshadow menu → Check for Updates… and Settings → Check now call [`check_for_updates`].
//! * [`open_update`] opens the release page that the check found, never a URL from the webview.

use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;

use crate::bridge::{APP_CHANNEL, AppState};
use crate::dto::{AppEventDto, ErrorDto, UpdateCheckDto, UpdateDto};
use crate::native::debug;

const FIRST_CHECK: Duration = Duration::from_secs(15);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const NOTIFIED_FILE: &str = "update-notified";

/// The newer release found last, if any.
#[derive(Default)]
pub struct Updates {
    latest: Mutex<Option<UpdateDto>>,
}

/// Start the periodic check (see the module docs for when it runs).
pub fn spawn_periodic(app: &AppHandle) {
    if cfg!(debug_assertions) && std::env::var_os(rainshadow_core::update::UPDATE_URL_ENV).is_none() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let on = app
                .try_state::<AppState>()
                .is_some_and(|s| s.settings.lock().expect("settings lock").check_updates);
            if on && let Err(e) = check(&app).await {
                debug(|| format!("update check: {}", e.message));
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// Ask GitHub; remember, announce and (once per version) notify a newer release.
async fn check(app: &AppHandle) -> Result<UpdateCheckDto, ErrorDto> {
    let current = rainshadow_version::VERSION.to_string();
    let release = rainshadow_core::update::latest_release(&format!("rainshadow/{current}"))
        .await
        .map_err(|e| ErrorDto { kind: "network".into(), message: e.to_string() })?;
    let latest = release.as_ref().map(|r| r.version.clone());
    let update = release
        .filter(|r| rainshadow_version::is_newer(&r.version, &current))
        .map(|r| UpdateDto { current: current.clone(), latest: r.version, url: r.url });
    debug(|| format!("update check: {current} → {latest:?}"));
    if let Some(u) = &update {
        let known = app.state::<Updates>().latest.lock().expect("updates lock").replace(u.clone());
        if known.as_ref() != Some(u) {
            let _ = app.emit(APP_CHANNEL, AppEventDto::UpdateAvailable { update: u.clone() });
        }
        notify_once(app, u);
    }
    Ok(UpdateCheckDto { current, latest, update })
}

fn notify_once(app: &AppHandle, u: &UpdateDto) {
    let Some(state) = app.try_state::<AppState>() else { return };
    if !state.settings.lock().expect("settings lock").notifications {
        return;
    }
    let path = state.config_dir.join(NOTIFIED_FILE);
    if std::fs::read_to_string(&path).is_ok_and(|v| v.trim() == u.latest) {
        return;
    }
    let shown = app
        .notification()
        .builder()
        .title(format!("rainshadow {} is available", u.latest))
        .body(format!("You have {}. Download it from GitHub.", u.current))
        .show();
    if shown.is_ok() {
        let _ = std::fs::remove_file(&path);
        let _ = crate::settings::write_private(&path, u.latest.as_bytes());
    }
}

/// The newer release found so far (the UI asks at startup; later ones arrive as events).
#[tauri::command]
pub async fn update_status(updates: State<'_, Updates>) -> Result<Option<UpdateDto>, ErrorDto> {
    Ok(updates.latest.lock().expect("updates lock").clone())
}

/// Check now, whatever the setting says (the user asked).
#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> Result<UpdateCheckDto, ErrorDto> {
    check(&app).await
}

/// Open the newer release's page in the browser.
#[tauri::command]
pub async fn open_update(updates: State<'_, Updates>) -> Result<(), ErrorDto> {
    let Some(url) = updates.latest.lock().expect("updates lock").as_ref().map(|u| u.url.clone()) else {
        return Err(ErrorDto::invalid("no update to open"));
    };
    std::process::Command::new("/usr/bin/open")
        .arg(&url)
        .spawn()
        .map(|_| ())
        .map_err(|e| ErrorDto { kind: "io".into(), message: format!("opening {url}: {e}") })
}
