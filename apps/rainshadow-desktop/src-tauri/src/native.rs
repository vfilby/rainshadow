//! Native integration (GUI.md §5): menu bar, dock badge, notifications.
//!
//! Menu items with rainshadow actions emit [`AppEventDto::Menu`] on [`APP_CHANNEL`]; the
//! frontend handles them. Their accelerators are owned by the menu, so the frontend must
//! not also bind those keys (it would see each press once from the menu and never as a
//! keydown on macOS anyway). On Windows and Linux the menu is drawn inside the window and
//! the keydown may also reach the webview; App.svelte drops the duplicate.
//!
//! Platform: the menu has a macOS layout (app menu with Services, Hide, …) and a File-menu
//! layout for the others, where muda leaves those predefined items disabled. On Linux the
//! menu is a GTK 3 menubar, which supports only the edit items and About among muda's
//! predefined items, so Minimize and Maximize are left out there. The badge is the macOS
//! dock badge; Windows and Linux have no equivalent here (`refresh_badge`).

use std::time::Instant;

use tauri::menu::{AboutMetadataBuilder, Menu, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, Wry};
use tauri_plugin_notification::NotificationExt;

use crate::attention::{badge_count, notification_for};
use crate::bridge::{APP_CHANNEL, AppState};
use crate::dto::{AppEventDto, BufferDto, MenuAction};

/// Menu item labels and accelerators for each rainshadow action.
pub fn menu_spec(a: MenuAction) -> (&'static str, Option<&'static str>) {
    use MenuAction::*;
    match a {
        Settings => ("Settings…", Some("CmdOrCtrl+,")),
        NewNetwork => ("New Network…", Some("CmdOrCtrl+N")),
        JoinNetwork => ("Join Network…", Some("CmdOrCtrl+J")),
        Invite => ("Invite to Network…", Some("CmdOrCtrl+I")),
        NewChannel => ("New Channel…", Some("CmdOrCtrl+T")),
        ToggleNicklist => ("Who Can Read", Some("CmdOrCtrl+Shift+L")),
        ToggleMsgids => ("Show Message IDs", Some("CmdOrCtrl+Shift+M")),
        ThemeSystem => ("System Theme", None),
        ThemeDark => ("Dark Theme", None),
        ThemeLight => ("Light Theme", None),
        // Not in the menu since phase R (⌘0 is Catch-up); kept for the contract.
        StatusBuffer => ("Status", None),
        QuickSwitcher => ("Jump to or Run…", Some("CmdOrCtrl+K")),
        PrevBuffer => ("Back", Some("CmdOrCtrl+[")),
        NextBuffer => ("Forward", Some("CmdOrCtrl+]")),
        // ⌥A in the webview (⌥ letters must type on non-US layouts while composing).
        NextUnread => ("Next for You", None),
        // Not in the menu since phase R: ⌥↑/⌥↓ select a line in the webview.
        PrevUnread => ("Previous Unread", None),
        Find => ("Find in Buffer…", Some("CmdOrCtrl+F")),
        SearchAll => ("Search All…", Some("CmdOrCtrl+Shift+F")),
        CatchUp => ("Catch-up", Some("CmdOrCtrl+0")),
        ToggleDensity => ("Letter / Log", Some("CmdOrCtrl+Shift+D")),
        KeysSheet => ("Keyboard Shortcuts", Some("CmdOrCtrl+/")),
        CheckForUpdates => ("Check for Updates…", None),
        // ⌘= shows as ⌘= (Safari's ⌘+ is the same key). ⌘0, the Mac's Actual Size, is Catch-up.
        ZoomIn => ("Zoom In", Some("CmdOrCtrl+=")),
        ZoomOut => ("Zoom Out", Some("CmdOrCtrl+-")),
        ZoomReset => ("Actual Size", None),
        Quit => ("Quit rainshadow", Some("CmdOrCtrl+Q")),
    }
}

pub fn build_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let item = |a: MenuAction| {
        let (label, accel) = menu_spec(a);
        let b = MenuItemBuilder::with_id(a.id(), label);
        match accel {
            Some(k) => b.accelerator(k).build(app),
            None => b.build(app),
        }
    };
    let about = AboutMetadataBuilder::new()
        .name(Some("rainshadow"))
        .version(Some(rainshadow_version::VERSION))
        .short_version(Some(rainshadow_version::GIT_HASH))
        .comments(Some("Private chat for small groups. MLS + X-Wing (post-quantum), no IDs on the server."))
        .build();
    let mac = cfg!(target_os = "macos");

    // macOS: the application menu. Elsewhere its items live in File and Help below.
    let app_menu = if mac {
        Some(
            SubmenuBuilder::new(app, "rainshadow")
                .about(Some(about.clone()))
                .item(&item(MenuAction::CheckForUpdates)?)
                .separator()
                .item(&item(MenuAction::Settings)?)
                .separator()
                .services()
                .separator()
                .hide()
                .hide_others()
                .show_all()
                .separator()
                // Ours, not `.quit()`: the webview warns first while a new device's history is
                // still going out (issue #1), then calls `bridge::quit`.
                .item(&item(MenuAction::Quit)?)
                .build()?,
        )
    } else {
        None
    };
    let mut file = SubmenuBuilder::new(app, "File")
        .item(&item(MenuAction::NewNetwork)?)
        .item(&item(MenuAction::JoinNetwork)?)
        .item(&item(MenuAction::Invite)?)
        .separator()
        .item(&item(MenuAction::NewChannel)?);
    if mac {
        file = file.separator().close_window();
    } else {
        // Settings and Quit are ours (see above); "Close Window" would just be Quit here.
        file = file.separator().item(&item(MenuAction::Settings)?).separator().item(&item(MenuAction::Quit)?);
    }
    let file = file.build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .separator()
        .item(&item(MenuAction::Find)?)
        .item(&item(MenuAction::SearchAll)?)
        .build()?;
    let theme = SubmenuBuilder::new(app, "Theme")
        .item(&item(MenuAction::ThemeSystem)?)
        .item(&item(MenuAction::ThemeDark)?)
        .item(&item(MenuAction::ThemeLight)?)
        .build()?;
    let mut view = SubmenuBuilder::new(app, "View")
        .item(&item(MenuAction::ToggleNicklist)?)
        .item(&item(MenuAction::ToggleDensity)?)
        .item(&item(MenuAction::ToggleMsgids)?)
        .separator()
        .item(&theme)
        .separator()
        .item(&item(MenuAction::ZoomIn)?)
        .item(&item(MenuAction::ZoomOut)?)
        .item(&item(MenuAction::ZoomReset)?);
    if mac {
        // "Enter Full Screen" is a macOS predefined item (disabled elsewhere by muda).
        view = view.separator().fullscreen();
    }
    let view = view.build()?;
    let mut window = SubmenuBuilder::new(app, "Window")
        .item(&item(MenuAction::QuickSwitcher)?)
        .item(&item(MenuAction::CatchUp)?)
        .item(&item(MenuAction::NextUnread)?)
        .item(&item(MenuAction::PrevBuffer)?)
        .item(&item(MenuAction::NextBuffer)?);
    if !cfg!(target_os = "linux") {
        // muda's GTK 3 menus can't minimize or maximize: they would be dead, greyed-out items
        // (Minimize still claiming Ctrl+M). The title bar has both.
        window = window.separator().minimize().maximize();
    }
    let window = window.build()?;
    let mut help = SubmenuBuilder::new(app, "Help").item(&item(MenuAction::KeysSheet)?);
    if !mac {
        help = help.separator().item(&item(MenuAction::CheckForUpdates)?).about(Some(about));
    }
    let help = help.build()?;
    match &app_menu {
        Some(app_menu) => Menu::with_items(app, &[app_menu, &file, &edit, &view, &window, &help]),
        None => Menu::with_items(app, &[&file, &edit, &view, &window, &help]),
    }
}

/// Menu click → `rainshadow://app` event (predefined items never reach here).
pub fn on_menu_event(app: &AppHandle, id: &str) {
    if let Some(action) = MenuAction::from_id(id) {
        let r = app.emit(APP_CHANNEL, AppEventDto::Menu { action });
        debug(|| format!("menu {id} -> {r:?}"));
    }
}

/// `RAINSHADOW_DEBUG=1`: log native decisions (badge, notifications) to stderr. Never logs
/// message text.
pub fn debug(msg: impl FnOnce() -> String) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("RAINSHADOW_DEBUG").is_some()) {
        eprintln!("rainshadow[native]: {}", msg());
    }
}

/// Recompute and set the dock badge from the tracked buffer counts. macOS only: Tauri's
/// `set_badge_count` is unsupported on Windows (a taskbar overlay icon would need per-count
/// bitmaps) and Linux (needs a launcher that implements the Unity badge protocol), so there
/// this is a no-op and the sidebar's counts are the only indicator.
pub fn refresh_badge(app: &AppHandle) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else { return };
    let count = {
        let bufs = state.badge_buffers.lock().expect("badge lock");
        badge_count(&bufs.values().cloned().collect::<Vec<BufferDto>>())
    };
    match app.get_webview_window("main") {
        Some(w) => {
            let r = w.set_badge_count(count);
            debug(|| format!("badge {count:?} -> {r:?}"));
        }
        None => debug(|| "badge: no main window".into()),
    }
}

/// Show a notification for `line` if it deserves one.
pub fn maybe_notify(app: &AppHandle, line: &rainshadow_core::ChatLine) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let notice = {
        let settings = state.settings.lock().expect("settings lock");
        let att = state.attention.lock().expect("attention lock");
        let place = state.badge_buffers.lock().expect("badge lock").get(&line.buffer).cloned();
        let network = line_network(&line.buffer)
            .and_then(|n| state.network_names.lock().expect("network names lock").get(&n).cloned());
        notification_for(line, place.as_ref(), network.as_deref(), &att.view, &settings)
    };
    let Some(n) = notice else { return };
    let mut b = app.notification().builder().title(&n.title);
    if let Some(body) = &n.body {
        b = b.body(body);
    }
    if cfg!(target_os = "linux") {
        // The click comes back with this id (`on_notification_action`).
        let id = state.attention.lock().expect("attention lock").notification_id(line.buffer.clone());
        b = b.id(id);
    }
    let shown = b.show();
    // Never log names or text, even in debug: only which kind of buffer it was.
    let kind = match &line.buffer {
        rainshadow_core::BufferId::Query { .. } => "query",
        rainshadow_core::BufferId::Channel { .. } => "channel",
        rainshadow_core::BufferId::Network(_) => "network",
        rainshadow_core::BufferId::Status => "status",
    };
    debug(|| format!("notify {kind} -> {:?}", shown.as_ref().map(|_| ())));
    if shown.is_ok() {
        state
            .attention
            .lock()
            .expect("attention lock")
            .remember_notified(line.buffer.clone(), Instant::now());
    }
}

fn line_network(b: &rainshadow_core::BufferId) -> Option<rainshadow_core::NetworkId> {
    use rainshadow_core::BufferId::*;
    match b {
        Status => None,
        Network(n) | Channel { network: n, .. } | Query { network: n, .. } => Some(*n),
    }
}

/// Linux: the notification server reported an action on one of our notifications. A click on
/// the notification itself (`tap`) brings the window forward and opens its buffer, since the
/// server activates nothing on its own. Registered on Linux only (lib.rs): on macOS a click
/// activates the app and `on_focus_changed` does the rest.
pub fn on_notification_action(app: &AppHandle, action: &str, id: Option<i32>) {
    if action != "tap" {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else { return };
    // Before the focus below, whose click-through approximation `clicked` turns off.
    let buffer = id.and_then(|id| state.attention.lock().expect("attention lock").clicked(id));
    debug(|| format!("notification clicked -> {}", if buffer.is_some() { "buffer" } else { "unknown" }));
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        // A Wayland compositor may only flag the window ("is ready") instead of raising it.
        let _ = w.set_focus();
    }
    if let Some(b) = buffer {
        let _ = app.emit(APP_CHANNEL, AppEventDto::OpenBuffer { buffer: (&b).into() });
    }
}

/// The main window gained or lost focus.
pub fn on_focus_changed(app: &AppHandle, focused: bool) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let open = {
        let mut att = state.attention.lock().expect("attention lock");
        att.view.window_focused = focused;
        if focused { att.take_click_through(Instant::now()) } else { None }
    };
    if let Some(b) = open {
        let _ = app.emit(APP_CHANNEL, AppEventDto::OpenBuffer { buffer: (&b).into() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_action_has_a_unique_id_and_shortcut() {
        let mut ids = std::collections::HashSet::new();
        let mut keys = std::collections::HashSet::new();
        for a in MenuAction::ALL {
            assert_eq!(MenuAction::from_id(&a.id()), Some(a));
            assert!(ids.insert(a.id()), "duplicate id {}", a.id());
            if let Some(k) = menu_spec(a).1 {
                assert!(keys.insert(k), "duplicate accelerator {k}");
            }
        }
        assert_eq!(MenuAction::from_id("nope"), None);
    }

    /// ⌥ shortcuts belong to the webview (REDESIGN §0): ⌥↑/⌥↓ select a line, ⌥A next for-you,
    /// ⌥⇥ previous buffer. A menu accelerator would swallow them.
    #[test]
    fn no_menu_accelerator_uses_option() {
        for a in MenuAction::ALL {
            if let Some(k) = menu_spec(a).1 {
                assert!(!k.contains("Alt"), "{a:?} binds {k}");
            }
        }
        assert_eq!(menu_spec(MenuAction::CatchUp).1, Some("CmdOrCtrl+0"));
    }
}
