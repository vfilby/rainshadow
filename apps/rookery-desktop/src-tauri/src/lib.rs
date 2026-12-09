//! rookery desktop: a Tauri 2 shell around `rookery-core` (GUI.md).
//!
//! The core runs in-process; keys and MLS state never leave Rust. The webview gets display
//! DTOs through the commands in [`bridge`] and core events on [`bridge::EVENT_CHANNEL`].
//!
//! Configuration (until a settings store exists):
//! * `ROOKERY_DATA_DIR` – local state directory (default `~/Library/Application Support/rookery`,
//!   the same as the TUI, so both clients can share one identity – but never run both at once).
//! * `ROOKERY_POLL_MS` – poll interval (default 2000).

pub mod bridge;
pub mod dto;

use std::path::PathBuf;
use std::time::Duration;

use rookery_core::{Client, ClientConfig};
use tauri::Manager;

pub fn run() {
    let data_dir = std::env::var_os("ROOKERY_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(ClientConfig::default_data_dir);
    let poll_ms: u64 = std::env::var("ROOKERY_POLL_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2000);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(move |app| {
            let mut cfg = ClientConfig::new(data_dir.clone());
            cfg.poll_interval = Duration::from_millis(poll_ms);
            let client = tauri::async_runtime::block_on(Client::open(cfg))?;
            bridge::spawn_event_forwarder(app.handle().clone(), &client);
            // `start` spawns the poller on the current tokio runtime.
            tauri::async_runtime::block_on(async { client.start() });
            // TODO(bridge/packaging, TEAM-GUI.md): mention/query notifications, dock badge.
            app.manage(bridge::AppState { client, data_dir: data_dir.clone(), poll_ms });
            Ok(())
        })
        .invoke_handler(bridge_handlers!())
        .build(tauri::generate_context!())
        .expect("error while building rookery desktop");

    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event
            && let Some(state) = handle.try_state::<bridge::AppState>()
        {
            let _ = tauri::async_runtime::block_on(state.client.shutdown());
        }
    });
}
