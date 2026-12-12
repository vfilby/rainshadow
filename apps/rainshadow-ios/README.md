# rainshadow for iOS (proof of concept)

A native SwiftUI app (iOS 17+, iPhone and iPad) on the same Rust core as the TUI and the
desktop app. No React Native, no Expo, no web view, no third-party Swift packages.

```
SwiftUI (apps/rainshadow-ios)
   │  JSON args / DTOs, file bytes                    ← display data only
   ▼
rainshadow-ffi (crates/rainshadow-ffi, staticlib)     C ABI: rs_init, rs_call
   │  same methods and argument names as the desktop bridge (bridge.rs)
   ▼
rainshadow-core (MLS / X-Wing, mailboxes, outbox, at-rest encryption)
```

Keys, MLS state and passcodes never leave Rust. Swift sees the display DTOs the desktop's
webview sees (`crates/rainshadow-dto`, shared with the desktop).

## Build and run

Needs Xcode 16+, [xcodegen](https://github.com/yonaskolb/XcodeGen) and the repo's pinned Rust
toolchain (`rustup` installs it). The iOS Rust targets are added on first build.

```sh
cd apps/rainshadow-ios
xcodegen generate              # writes Rainshadow.xcodeproj (not committed)
open Rainshadow.xcodeproj      # Run on a simulator or device
```

The target's first build phase runs `scripts/build-rust.sh`, which builds `rainshadow-ffi`
(always optimized) for the slice being built:
`target/aarch64-apple-ios-sim/release` or `target/aarch64-apple-ios/release`. By hand:
`scripts/build-rust.sh sim|device`.

On a device: set your team in Signing & Capabilities (`DEVELOPMENT_TEAM` in `project.yml`).
Face ID unlock needs a signed build on a device with Face ID set up; on the simulator Settings
says it's unavailable and the passcode is used.

A server to talk to: from the repo root, `scripts/demo.sh` starts one reachable on the LAN and
prints a creation link. In the app: get started → passcode → **Create a network** → paste the
link (or scan it as a QR code). Invite people from the network's ⋯ menu (QR code, copy, share). Add another of your own devices
with `/device link` (a QR code for another phone to scan in Join a network, or copy the link).

### End-to-end test

```sh
scripts/e2e.sh        # on the "Rainshadow-POC" simulator, or pass a simulator id
```

Starts a real `rainshadow-server` and a headless second user
(`crates/rainshadow-ffi/examples/peer.rs`), then a UI test drives the app: first-run passcode,
create a network from a creation link, make an invite (read off the QR sheet and handed to
the peer), create `#general`, wait for the peer to join, exchange messages, background the
app (it locks), wrong passcode refused, right passcode unlocks. Screenshots:
`build/e2e-shots/`. `cargo test -p rainshadow-ffi` covers the bridge itself (lifecycle,
two clients through the C ABI against a real server, files, no plaintext on disk).

## Security model

Everything the desktop does (SPEC §9.1, GUI.md §2), plus what a phone needs:

| | |
|---|---|
| Encrypted at rest, always | First run asks for a passcode (8+ characters) before anything is written. Core's `atrest::create_encrypted` makes the vault first, so no identity key ever touches flash in plaintext. Argon2id (64 MiB, 3 passes). |
| Face ID | Optional. A random wrapping key in the Keychain behind `BiometryCurrentSet`, `WhenPasscodeSetThisDeviceOnly`, not synced. Re-enrolling a face invalidates it; the passcode always works. |
| Locks when you leave | Going to the background shuts the core down and every decrypted line, image and export is dropped. Calls still in flight get a second, then are aborted (a half-sent message is in the persistent outbox), and `lock` waits until the engine and its data key are gone. An unlock still running when the app leaves (Argon2id takes a moment) is refused afterwards, so the core can't start behind your back. Coming back needs Face ID or the passcode. |
| App switcher | Content is covered by the mark whenever the app isn't active, so no message lands in a system snapshot. |
| iOS file protection | Data dir is `NSFileProtectionComplete` (entitlement default plus explicitly on the dir and its files), excluded from iCloud/device backups (restored MLS state would fork groups), not exposed in the Files app. |
| Keyboards | Third-party keyboards are refused app-wide (they can log what you type). |
| Pasteboard | Invite links are copied local-only (no Universal Clipboard) and expire after 2 minutes; their text isn't selectable and the share sheet has no Copy, so there's no other way onto the pasteboard. Other copies are local-only. Pasting uses `PasteButton`, so the app never reads the clipboard on its own. |
| Guessing | After three wrong passcodes each try waits longer (1 s doubling to 60 s), on top of Argon2id. |
| Links | Message links are styled but never tappable or fetched; a label that differs from its URL shows the URL. A pasted `rainshadow://` link can't be sent into a conversation by accident. |
| Photos | Re-encoded before sending, which drops EXIF/GPS. |
| Files | Received files open nowhere: the share sheet hands them to what you choose, from a protected temp copy that's deleted afterwards. Image previews stay in memory. |
| QR scanning | VisionKit, on device; only `rainshadow://` codes are accepted. |
| No URL scheme | Other apps can't push links into rainshadow. |
| Remote strings | Control and bidi characters are stripped in Rust before display (as on the desktop). |
| Plain-HTTP servers | Network details warn when the server doesn't use TLS (content is still end-to-end encrypted; the connection itself is visible). |
| Notifications | Off until turned on in Settings. Other members' apps wake this iPhone through the push relay the build names; the rainshadow server isn't involved (SPEC §8.9). Lock screen shows "New activity" by default; "Network, channel and who" or "The message itself" are sealed by the sender to a per-group notify key, opened by the Notification Service Extension. The extension reads only those keys, from a keychain group it shares with the app (after first unlock, this device only), never the app's own items or its data. |

Erasing (Settings) needs the passcode, removes the Keychain item and the data dir, and refuses while anything still holds the engine (so nothing writes files back).

## Limits of the POC

- Messages are fetched only while the app is open and unlocked; a notification says that
  something arrived (and, if you chose, what), then opening the app fetches it. Background
  fetch is off because the app locks in the background by design.
- One data dir per install; no import from the desktop (MLS state can't safely be copied).
- Not ported yet: catch-up screen (For you is), search, highlights, channel rename/group from
  the UI (the slash commands work), the full command receipts.
- Screen recording isn't blocked (iOS can't prevent it); screenshots aren't either.

## Notifications

Set the push relay in `project.yml` (or on the `xcodebuild` command line) before building:
`RS_PUSH_RELAY_URL` (its public HTTPS URL), `RS_PUSH_RELAY_KEY_ID` and `RS_PUSH_RELAY_KEY` (from
`rainshadow-push key list`). Empty means the build has no notifications (Settings says so).
Debug builds use the APNs sandbox, Release builds production (`RS_APNS_ENV`). Signing needs a
team with the Push Notifications capability and a keychain group
`<team>.com.eff3.rainshadow.shared` for the app and the `RainshadowNotify` extension; the relay
runs with that team's APNs key and `--apns-topic com.eff3.rainshadow.ios` ([Run a push relay](https://github.com/vfilby/rainshadow/wiki/Run-a-push-relay)).

## TestFlight

`.github/workflows/ios-testflight.yml` runs on pushes to `main` that touch the app or the
crates it links (and by hand: `gh workflow run ios-testflight`). It runs
`cargo test -p rainshadow-ffi`, archives the Release configuration, uploads it to App Store
Connect. The version is the repo's (`scripts/version.sh`, the same X.Y.Z as the GitHub
release built from that commit); the build number is the commit count on `main`. Until the
secrets below exist, pushes run the tests and skip the upload.

Release is signed by hand (`project.yml`, `ExportOptions.plist`); Debug stays automatic.

One-time setup, in the Apple developer portal and App Store Connect:

1. App IDs `com.eff3.rainshadow.ios` (capabilities: Push Notifications, Data Protection:
   Complete Protection) and `com.eff3.rainshadow.ios.notify` (none needed).
2. App Store provisioning profiles for the distribution certificate, named exactly
   `Rainshadow App Store` (app) and `Rainshadow Notify App Store` (extension).
3. An app record in App Store Connect for `com.eff3.rainshadow.ios`, with an internal
   TestFlight group that has "automatically distribute" on.

Repository secrets (the first six are the same values as in the other iOS repos; GitHub
can't copy them, so set them again):

| Secret | |
|---|---|
| `APPLE_TEAM_ID` | Team ID |
| `ASC_KEY_ID`, `ASC_ISSUER_ID`, `ASC_API_KEY_P8` | App Store Connect API key (the `.p8` file's text) |
| `SWIFT_CERTIFICATE_P12`, `SWIFT_CERTIFICATE_PASSWORD` | Apple Distribution certificate, base64 `.p12`, and its password |
| `SWIFT_PROVISIONING_PROFILE` | `Rainshadow App Store`, base64 |
| `SWIFT_NOTIFY_PROVISIONING_PROFILE` | `Rainshadow Notify App Store`, base64 |

```sh
gh secret set APPLE_TEAM_ID                                # prompts for the value
gh secret set ASC_API_KEY_P8 < AuthKey_XXXXXXXXXX.p8
base64 -i dist.p12 | gh secret set SWIFT_CERTIFICATE_P12
base64 -i Rainshadow_App_Store.mobileprovision | gh secret set SWIFT_PROVISIONING_PROFILE
base64 -i Rainshadow_Notify_App_Store.mobileprovision | gh secret set SWIFT_NOTIFY_PROVISIONING_PROFILE
```

Notifications in TestFlight builds: set the repository variables `RS_PUSH_RELAY_URL`,
`RS_PUSH_RELAY_KEY_ID` and `RS_PUSH_RELAY_KEY` (`gh variable set …`; the key is the relay's
public key). Unset, the build has no notifications. TestFlight builds use production APNs.

Export compliance: `Info.plist` sets `ITSAppUsesNonExemptEncryption` to false. The app's
encryption is standard algorithms from libraries, not Apple's; for that Apple asks only for
the French encryption declaration, and only if the app is available in France (App Store
Connect help, "Export compliance documentation for encryption"). Availability is limited to
the United States and Canada, so no documentation is required. With the key true and no
`ITSEncryptionExportComplianceCode`, App Store Connect rejects the upload. Before adding
France: file the declaration under App Information, App Encryption Documentation, set the
key to true and add the code Apple issues. US export rules (BIS) are a separate matter from
Apple's form.
