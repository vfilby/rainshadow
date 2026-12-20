//! rainshadow desktop: a Tauri 2 shell around `rainshadow-core` (GUI.md).
//!
//! The core runs in-process; keys and MLS state never leave Rust. The webview gets display
//! DTOs through the commands in [`bridge`], core events on [`bridge::EVENT_CHANNEL`] and
//! native UI events (menu, notification click-through) on [`bridge::APP_CHANNEL`].
//!
//! Configuration:
//! * `RAINSHADOW_DATA_DIR` – local state directory (default `ClientConfig::default_data_dir`:
//!   `~/Library/Application Support/rainshadow` on macOS, `%APPDATA%\rainshadow` on Windows,
//!   `~/.local/share/rainshadow` on Linux), the same as the TUI, so both clients share one
//!   identity; core's data-dir lock stops them running at once and the app shows that as a
//!   startup error with Retry.
//! * `RAINSHADOW_POLL_MS` – poll interval override; otherwise Settings (default 2000).
//! * `RAINSHADOW_UPDATE_URL` – where to look for releases (testing; see update.rs).
//! * GUI settings: `settings.json` in Tauri's app config dir (`~/Library/Application Support/com.eff3.rainshadow`
//!   on macOS, `%APPDATA%\com.eff3.rainshadow` on Windows, `~/.config/com.eff3.rainshadow` on Linux).
//!
//! Platform: the shell builds for macOS, Windows and Linux. macOS-only pieces (Touch ID in
//! keychain.rs, the dock badge) degrade to "not available" elsewhere; secret_clip.rs marks
//! invite links for clipboard managers on macOS and Linux. The webview learns the platform
//! from `app_info.os`. On Linux the webview is WebKitGTK; see [`run`] for its DMA-BUF switch.

pub mod attention;
pub mod bridge;
pub mod dto;
pub mod e2e;
pub mod keychain;
pub mod native;
pub mod secret_clip;
pub mod settings;
pub mod update;

use std::path::PathBuf;

use rainshadow_core::ClientConfig;
use tauri::{Manager, WindowEvent};

pub fn run() {
    // WebKitGTK's DMA-BUF renderer shows a blank or white window on some GPU drivers (NVIDIA's
    // proprietary driver above all, often under Wayland), a known Tauri-on-Linux problem.
    // Turning it off costs little for a chat window, so do that unless the user chose.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: first thing in `run`, before Tauri or any of our code starts a thread, so
        // nothing else can be reading the environment.
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }
    let env_data_dir = std::env::var_os("RAINSHADOW_DATA_DIR").map(PathBuf::from);
    let poll_override: Option<u64> = std::env::var("RAINSHADOW_POLL_MS").ok().and_then(|s| s.parse().ok());

    let app = tauri::Builder::default()
        // Must be first: a second launch focuses the running window and exits.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        // Used from Rust only (bridge.rs reveal/open, update.rs); no JS capability is granted.
        .plugin(tauri_plugin_opener::init())
        .menu(native::build_menu)
        .on_menu_event(|app, ev| native::on_menu_event(app, ev.id().as_ref()))
        .on_window_event(|window, ev| {
            if let WindowEvent::Focused(f) = ev {
                native::on_focus_changed(window.app_handle(), *f);
            }
        })
        .setup(move |app| {
            let config_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| ClientConfig::default_data_dir().join("desktop"));
            settings::tighten(&config_dir);
            app.manage(bridge::AppState::new(env_data_dir.clone(), config_dir, poll_override));
            app.manage(update::Updates::default());
            let handle = app.handle().clone();
            // Linux notification servers report clicks (native::on_notification_action).
            #[cfg(target_os = "linux")]
            {
                use tauri_plugin_notification::NotificationExt;
                let h = handle.clone();
                let _ = app.notification().on_action(move |a| {
                    native::on_notification_action(&h, a.action_id(), a.notification().map(|n| n.id()))
                });
            }
            e2e::maybe_spawn_stdin_driver(&handle);
            update::spawn_periodic(&handle);
            let state = app.state::<bridge::AppState>();
            // Text size from the saved settings, before the page shows.
            let ui_scale = state.settings.lock().expect("settings lock").ui_scale;
            bridge::apply_ui_scale(&handle, ui_scale);
            // A locked data dir (TUI running) is not fatal: the UI shows the error + Retry.
            if let Err(e) = tauri::async_runtime::block_on(state.start(&handle)) {
                eprintln!("rainshadow: core not started: {e}");
            }
            Ok(())
        })
        .invoke_handler(bridge_handlers!())
        .build(tauri::generate_context!())
        .expect("error while building rainshadow desktop");

    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event
            && let Some(state) = handle.try_state::<bridge::AppState>()
        {
            tauri::async_runtime::block_on(state.shutdown());
            // The window-state plugin has just written its file with default permissions.
            settings::tighten(&state.config_dir);
        }
    });
}
