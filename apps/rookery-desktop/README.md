# rookery desktop

The macOS app: a Tauri 2 shell around `rookery-core` with a Svelte 5 UI. The core (keys,
MLS state, crypto) runs in-process in Rust; the webview only sees display data. Design:
[`../../GUI.md`](../../GUI.md).

## Develop

```sh
cd apps/rookery-desktop
pnpm install
pnpm dev                 # UI in a browser against MockBackend (no Rust, no crypto)
pnpm tauri dev           # the real app, hot-reloading the UI
```

`pnpm dev` opens `http://localhost:1420`; add `?empty` to start at first run. Inside the app
`createBackend()` picks the Tauri backend automatically.

Environment for the real app:

| Variable | Default | |
|---|---|---|
| `ROOKERY_DATA_DIR` | `~/Library/Application Support/rookery` | core state; shared with the TUI |
| `ROOKERY_POLL_MS` | Settings → poll interval (2000) | overrides the setting at launch |

The TUI and the app share the default data dir (one identity), but only one client can
have it open: the second one gets a "locked" startup error. The app shows it with a
Retry button instead of quitting; use `ROOKERY_DATA_DIR` to run both side by side as two
different identities.

GUI-only settings (theme, font, notifications, msgids, nicklist, poll interval) are in
`~/Library/Application Support/co.filby.rookery/settings.json`; window size and position
are restored by the window-state plugin.

## Build the .app

```sh
cd apps/rookery-desktop
pnpm tauri build --debug --bundles app      # target/debug/bundle/macos/rookery.app
pnpm tauri build --bundles app,dmg          # release .app + .dmg under target/release/bundle/
```

(`target/` is the workspace target dir at the repo root.) Icons come from
`assets/raven.svg`; regenerate them with `pnpm icons`.

### Signing for local use

Tauri ad-hoc signs the bundle (`codesign -s -`) when no signing identity is configured,
which is enough to run it on the Mac that built it. If macOS still refuses to open it
(e.g. after copying it from another machine, which adds the quarantine attribute):

```sh
APP=target/debug/bundle/macos/rookery.app          # from the repo root
xattr -dr com.apple.quarantine "$APP"              # drop the download quarantine flag
codesign --force --deep --sign - "$APP"            # re-apply an ad-hoc signature
codesign --verify --deep --strict --verbose=2 "$APP"
open "$APP"
```

Notifications: macOS asks for permission on the first notification; manage it in
System Settings → Notifications → rookery. An unsigned/ad-hoc build gets a new identity
each rebuild, so macOS may ask again.

### Distribution (not done)

Shipping to other Macs needs a Developer ID Application certificate and notarization:
set `bundle.macOS.signingIdentity` in `src-tauri/tauri.conf.json` (or `APPLE_SIGNING_IDENTITY`),
then `APPLE_ID` / `APPLE_PASSWORD` (app-specific) / `APPLE_TEAM_ID` for `tauri build` to
notarize and staple. Out of scope for the prototype.

## Native integration

| | |
|---|---|
| Menu bar | rookery (About, Settings ⌘,), File (New Network ⌘N, Join ⌘J, Invite ⌘I, New Channel ⌘T), Edit (standard + Find ⌘F), View (Nicklist ⌘⇧L, Msgids ⌘⇧M, Theme), Window (Quick Switcher ⌘K, Status ⌘0, ⌘[ / ⌘], ⌥↑/⌥↓ unread). Actions arrive in the UI as `rookery://app` `menu` events. |
| Notifications | mentions and query messages, unless the window is focused on that buffer. Clicking one activates the app; if that happens within 30 s the app opens that buffer (`open_buffer` event). |
| Dock badge | unread mentions + unread query lines. |
| Single instance | a second launch focuses the running window. |
