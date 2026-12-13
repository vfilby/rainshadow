# rainshadow desktop

The desktop app for macOS, Windows and Linux: a Tauri 2 shell around `rainshadow-core` with a
Svelte 5 UI. The core (keys, MLS state, crypto) runs in-process in Rust; the webview only
sees display data. Design: [`../../GUI.md`](../../GUI.md).

Platform differences live in two places: `src-tauri` keeps the macOS-only pieces behind
`cfg(target_os = "macos")` (Touch ID, the concealed pasteboard, the dock badge, the app
menu), the Linux ones behind `cfg(target_os = "linux")` (invite links marked secret for
clipboard managers, notification clicks, the WebKitGTK DMA-BUF switch in `lib.rs`), and
reports `app_info.os`; `src/lib/platform.ts` turns that into shortcut glyphs
(`⌘⇧L` or `Ctrl+Shift+L`), wording ("this Mac" / "this computer", Finder / Explorer) and the
`mac` / `windows` / `linux` class on `<html>`. In the browser mock, `?os=windows` previews
another platform. Windows and Linux builds come from `.github/workflows/desktop.yml` (NSIS +
MSI; AppImage + .deb built on Ubuntu 22.04 for an old enough glibc; all unsigned); nobody has
to build them locally. To build on Linux, install the WebKitGTK and GTK dev packages
(wiki/Build-from-source.md) and run `just release`.

## Develop

```sh
cd apps/rainshadow-desktop
pnpm install
pnpm dev                 # UI in a browser against MockBackend (no Rust, no crypto)
pnpm tauri dev           # the real app, hot-reloading the UI
```

`pnpm dev` opens `http://localhost:1420`; add `?empty` to start at first run, `?setup` for the
new-data-dir encryption screen (`?setup&empty` is a real first launch). Inside the app
`createBackend()` picks the Tauri backend automatically. The mock takes any well-formed
creation link (`rainshadow://127.0.0.1:7878/create?v=3&tls=0&t=<anything>`), once per ticket;
against a real server, mint one with `rainshadow-server --db <db> ticket --url <public url>`.

Environment for the real app:

| Variable | Default | |
|---|---|---|
| `RAINSHADOW_DATA_DIR` | `~/Library/Application Support/rainshadow` | core state; shared with the TUI |
| `RAINSHADOW_POLL_MS` | Settings → poll interval (2000) | overrides the setting at launch |
| `RAINSHADOW_UPDATE_URL` | GitHub's latest release | where to look for updates (testing; also turns the periodic check on in debug builds) |

The TUI and the app share the default data dir (one identity), but only one client can
have it open: the second one gets a "locked" startup error. The app shows it with a
Retry button instead of quitting; use `RAINSHADOW_DATA_DIR` to run both side by side as two
different identities.

GUI-only settings (theme, font, notifications, msgids, nicklist, poll interval, developer
mode) are in
`~/Library/Application Support/com.eff3.rainshadow/settings.json`; window size and position
are restored by the window-state plugin.

## Build the .app

```sh
cd apps/rainshadow-desktop
pnpm tauri build --debug --bundles app      # target/debug/bundle/macos/rainshadow.app
pnpm tauri build --bundles app,dmg          # release .app + .dmg under target/release/bundle/
```

(`target/` is the workspace target dir at the repo root.) Icons come from
`assets/rainshadow.svg`; regenerate them with `pnpm icons`.

### Signing for local use

Tauri ad-hoc signs the bundle (`codesign -s -`) when no signing identity is configured,
which is enough to run it on the Mac that built it. If macOS still refuses to open it
(e.g. after copying it from another machine, which adds the quarantine attribute):

```sh
APP=target/debug/bundle/macos/rainshadow.app          # from the repo root
xattr -dr com.apple.quarantine "$APP"              # drop the download quarantine flag
codesign --force --deep --sign - "$APP"            # re-apply an ad-hoc signature
codesign --verify --deep --strict --verbose=2 "$APP"
open "$APP"
```

Notifications: macOS asks for permission on the first notification; manage it in
System Settings → Notifications → rainshadow. An unsigned/ad-hoc build gets a new identity
each rebuild, so macOS may ask again.

### Distribution

Every push to main that touches the app or the crates runs `.github/workflows/desktop.yml`:
it builds a universal (Apple silicon + Intel) `rainshadow.app` on a macOS runner, stamped
with the build's version (`scripts/version.sh`; see [Build from source](https://github.com/vfilby/rainshadow/wiki/Build-from-source#versions-and-releases)), and publishes GitHub
release `vX.Y.Z` at that commit with `rainshadow-X.Y.Z-macos-universal.dmg`, a `.zip` of the
app and `SHA256SUMS`; the notes list the commits since the previous release. Run it by hand
(Actions → desktop → Run workflow) on main to re-release the head, or on a branch to build
it into a workflow artifact without releasing.

Without secrets the app is ad-hoc signed, so other Macs quarantine the download and the
first launch needs System Settings → Privacy & Security → "Open Anyway" (the release notes
say so). For a Developer ID signed, notarized app, add repository secrets
`APPLE_CERTIFICATE` (base64 `.p12` of a Developer ID Application certificate),
`APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, and for notarization `APPLE_ID`,
`APPLE_PASSWORD` (app-specific) and `APPLE_TEAM_ID`; `tauri build` signs, notarizes and
staples. Not tried yet with a real certificate.

### Updates

The app looks for a newer release (`src-tauri/src/update.rs`, `rainshadow_core::update`): 15 s
after launch and every 6 hours in release builds, while Settings → Check for updates is on
(the default). It asks `api.github.com` for the latest release, over the same TLS 1.3 setup
as server connections, with nothing but a `rainshadow/X.Y.Z` user agent. A newer version
shows a banner (Download opens the release page, Later hides it until the next launch or a
newer release) and, once per version and only with notifications on, a macOS notification.
rainshadow menu → Check for Updates… and Settings → Check now ask at once and say "is the
latest version" otherwise. There's no self-install: download the new `.dmg` and replace the
app. In the browser, `?update` makes the mock report a newer release.

### Encryption at rest

New data dirs are encrypted by default (SPEC §9.1). When the data dir is new (no vault, no
state files), the app shows a one-time setup screen before the core starts: choose a
passcode (and "Unlock with Touch ID too" where the build allows it), and the dir is created
encrypted from the first byte. "Continue without encryption" is the explicit opt-out; it
starts the core in plaintext, which writes `state.json`, so the dir is no longer new and the
screen doesn't come back. Settings → Encryption can encrypt, change the passcode, or decrypt
later. Existing plaintext dirs (e.g. one the TUI made) open as before.

### Touch ID unlock (needs real signing; untested)

Encryption at rest works in every build with the passcode.
"Unlock with Touch ID" keeps a wrapping key in the **data-protection Keychain**
(`kSecUseDataProtectionKeychain`) behind `kSecAccessControlBiometryCurrentSet`. macOS only
allows that for an app signed with a keychain access group, which is a restricted
entitlement, so ad-hoc and unsigned builds (and `cargo test`) get `errSecMissingEntitlement`
(-34018); the app catches it and Settings says Touch ID needs a signed build. To enable it:

1. An Apple Developer account; register an explicit App ID `com.eff3.rainshadow` and make a
   **macOS provisioning profile** for it (Development for local builds, Developer ID for
   distribution).
2. An entitlements file, e.g. `src-tauri/rainshadow.entitlements`:
   ```xml
   <key>com.apple.application-identifier</key><string>TEAMID.com.eff3.rainshadow</string>
   <key>com.apple.developer.team-identifier</key><string>TEAMID</string>
   <key>keychain-access-groups</key><array><string>TEAMID.com.eff3.rainshadow</string></array>
   ```
3. In `tauri.conf.json` → `bundle.macOS`: `"signingIdentity"` (Apple Development or Developer
   ID Application), `"entitlements": "rainshadow.entitlements"`, and embed the profile with
   `"files": { "embedded.provisionprofile": "<path to .provisionprofile>" }`. Hardened runtime
   is on by default in Tauri's signing.
4. Check: `codesign -d --entitlements - rainshadow.app` lists the access group, and Settings →
   Encryption no longer shows the "needs a signed build" note.

Nothing here has been tried with a real certificate: only the unsigned fallback is verified.
The passcode always keeps working, and removing Touch ID (or changing fingerprints, which
invalidates the item) never locks you out.

## Native integration

| | |
|---|---|
| Menu bar | rainshadow (About, Settings ⌘,), File (New Network ⌘N, Join ⌘J, Invite ⌘I, New Channel ⌘T), Edit (standard + Find ⌘F), View (Nicklist ⌘⇧L, Msgids ⌘⇧M, Theme), Window (Quick Switcher ⌘K, Status ⌘0, ⌘[ / ⌘], ⌥↑/⌥↓ unread). Actions arrive in the UI as `rainshadow://app` `menu` events. |
| Notifications | mentions and query messages, unless the window is focused on that buffer. Clicking one activates the app; if that happens within 30 s the app opens that buffer (`open_buffer` event). |
| Dock badge | unread mentions + unread query lines. |
| Single instance | a second launch focuses the running window. |
| Notification detail | Settings → Notifications: **name only** (default: "alice in #general"), name and text, or nothing ("rainshadow · new message"). Notifications live outside rainshadow's encryption (lock screen, Notification Center). |
| Clipboard | invite links are copied natively, marked `org.nspasteboard.ConcealedType` (clipboard managers skip them) and cleared after 2 minutes unless you copied something else since. |
| Files | GUI settings and window state live in `~/Library/Application Support/com.eff3.rainshadow/` (0700, files 0600), separate from the core data dir. |

## Smoke-testing the real app

WebDriver can't drive WKWebView, so debug builds have a small stdin driver (`src-tauri/src/e2e.rs`):
with `RAINSHADOW_E2E_STDIN=1`, every stdin line is evaluated as JS in the main window, and the
page reports back with `window.__TAURI_INTERNALS__.invoke("e2e_report", { text })`, printed
as `E2E <text>` on stdout. Release builds don't include the driver.

```sh
pnpm tauri build --debug --bundles app
mkfifo /tmp/rk-in; sleep 1000000 > /tmp/rk-in &           # keep stdin open
RAINSHADOW_E2E_STDIN=1 RAINSHADOW_DATA_DIR=/tmp/rk-alice \
  ../../target/debug/bundle/macos/rainshadow.app/Contents/MacOS/rainshadow-desktop < /tmp/rk-in &
echo 'window.__TAURI_INTERNALS__.invoke("e2e_report", { text: document.title })' > /tmp/rk-in
```

A new data dir opens on the encryption setup screen; to get past it from the driver, send
`window.__TAURI_INTERNALS__.invoke("skip_encryption")` (plaintext) or
`invoke("setup_encryption", { passcode: "…" })`, then reload the page (`location.reload()`).

Pair it with a `rainshadow-server` on a spare port and a `rainshadow` TUI (in tmux) as the other user.
