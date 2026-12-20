# Build from source

This page shows how to build, run, and test rainshadow from a clone of the repository, how the
code is organized, and how releases work. It's for contributors.

## Before you begin

Install these yourself:

- [rustup](https://rustup.rs). It installs the Rust toolchain pinned in `rust-toolchain.toml` on
  first use.
- A C toolchain, for the bundled SQLite and the TLS library. On macOS, the Xcode Command Line
  Tools (`xcode-select --install`). On Linux, a C and C++ compiler, `cmake`, `perl`, and
  `pkg-config`, for example `sudo apt install build-essential cmake perl pkg-config` on Debian
  or Ubuntu.
- [just](https://github.com/casey/just), for the build recipes: `brew install just`.
- Node.js 20.19 or later (or 22.12 or later) and [pnpm](https://pnpm.io), for the desktop app.
- For the desktop app on Linux: the WebKitGTK and GTK development packages. On Debian or
  Ubuntu (22.04 or later):

  ```sh
  sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
    librsvg2-dev libxdo-dev libssl-dev patchelf file curl
  ```

  Other distributions need the same libraries; see the
  [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/#linux).
- For the iOS app: Xcode 16 or later and [XcodeGen](https://github.com/yonaskolb/XcodeGen).
- For the Android app: JDK 17 or later and the Android SDK with an NDK.

To check what's missing, run:

```sh
just doctor
```

It installs nothing and says how to get each missing piece.

## Set up the repository

```sh
git clone https://github.com/vfilby/rainshadow.git
cd rainshadow
just setup
```

`just setup` installs the pinned Rust toolchain, the desktop app's `node_modules`, and the
browsers for the interface tests.

## Build and run

| Recipe | What it does |
|---|---|
| `just build` | Builds every crate in debug mode. |
| `just tui` | Runs the terminal client. Arguments pass through, for example `just tui --fake`. |
| `just dev` | Runs the desktop app with the interface hot-reloading. |
| `just ui` | Runs the desktop interface in a browser against a mock backend, with no Rust and no cryptography. |
| `just app` | Builds a debug desktop app in `target/debug/bundle/`: `rainshadow.app` on macOS, an NSIS installer on Windows, a `.deb` on Linux. |
| `just release` | Builds the release desktop bundles in `target/release/bundle/`: the `.app` and `.dmg` on macOS, the NSIS installer and `.msi` on Windows, the AppImage and `.deb` on Linux. |
| `just android` | Builds a debug Android APK for `arm64-v8a`. |
| `just android-run` | Builds the debug Android app and installs it on the connected device or emulator. |
| `just android-release` | Builds a release APK for every ABI, signed with the debug key. |
| `just demo` | Starts a local demo server and prints the commands for two clients. |

Run `just` with no arguments to list every recipe.

Without `just`, the recipes are plain `cargo` and `pnpm` commands:

```sh
cargo build --workspace
cargo test --workspace
cd apps/rainshadow-desktop && pnpm install && pnpm tauri build --bundles app
```

On Linux, build the AppImage and `.deb` instead:

```sh
cd apps/rainshadow-desktop && pnpm install && pnpm tauri build --bundles appimage,deb
```

To run the Linux build without packaging it, run `target/release/rainshadow-desktop`.

### Run the iOS app

```sh
cd apps/rainshadow-ios
xcodegen generate
open Rainshadow.xcodeproj
```

Then click **Run** in Xcode. The first build phase compiles the Rust core for the simulator or
device. To run on a device, set your team in **Signing & Capabilities**. The app's
[README](https://github.com/vfilby/rainshadow/blob/main/apps/rainshadow-ios/README.md) covers
notifications, TestFlight, and its end-to-end test.

### Run the Android app

```sh
just android-run
```

On an emulator, plain HTTP is allowed only to loopback. Forward the demo server's port first
with `adb reverse tcp:7878 tcp:7878`, and use `http://127.0.0.1:7878` links. The debug build
installs as `com.eff3.rainshadow.debug`, next to a released one. The app's
[README](https://github.com/vfilby/rainshadow/blob/main/apps/rainshadow-android/README.md) covers
the release key.

### Try two clients against a local server

1. Start a demo server:

   ```sh
   just demo
   ```

   It prints a creation link and the commands for two terminal clients, each with its own data
   directory.
1. In the first client, create a network with the creation link, then run `/network invite`.
1. In the second client, run `/network join <invite link> <nick>`.

## Test

| Recipe | What it runs |
|---|---|
| `just test` | Rust tests for the whole workspace, and the frontend unit tests. |
| `just e2e` | Playwright tests of the desktop interface against the mock backend. |
| `just check` | Clippy with warnings as errors, and `svelte-check`. |
| `just all` | Everything a change must pass before it merges. |

Security-relevant tests live in `crates/rainshadow-core/src/adversarial_tests.rs`,
`policy.rs`, and `rotation_tests.rs`. The end-to-end tests in `crates/rainshadow-e2e` run a real
server over HTTP with real clients, then scan the server's database for plaintext.

## Repository layout

| Path | Contents |
|---|---|
| `crates/rainshadow-proto` | Wire formats, key and mailbox derivation, the outer seal, links. Normative for the protocol. |
| `crates/rainshadow-core` | The client engine: MLS, mailboxes, local state, encryption at rest. Shared by every client. |
| `crates/rainshadow-commands` | The slash-command parser shared by every client. |
| `crates/rainshadow-server` | The relay server (axum and SQLite). |
| `crates/rainshadow-push` | The push relay for notifications. |
| `crates/rainshadow-tui` | The terminal client. |
| `crates/rainshadow-dto` | Display data shared by the graphical clients. |
| `crates/rainshadow-ffi` | C ABI for iOS and JNI for Android over the core. Keys stay in Rust. |
| `crates/rainshadow-version` | Version and commit stamping for every binary. |
| `crates/rainshadow-e2e` | End-to-end tests. |
| `apps/rainshadow-desktop` | The desktop app for macOS, Windows, and Linux (Tauri 2 and Svelte 5). |
| `apps/rainshadow-ios` | The iOS app (SwiftUI). |
| `apps/rainshadow-android` | The Android app (Kotlin and Jetpack Compose). |
| `docker/` | Container images and Compose files for the server and push relay. |
| `HomebrewFormula/` | Homebrew formulas. The repository is its own tap. |
| `wiki/` | Source for this wiki. |
| `SPEC.md` | The protocol specification. |

## Versions and releases

Versions are `MAJOR.MINOR.PATCH`, for example `0.2.17`.

- `MAJOR.MINOR` is in the `VERSION` file, and changes only with `scripts/bump.sh minor` or
  `scripts/bump.sh major`.
- `PATCH` is the number of commits since `VERSION` last changed, so every commit has its own
  version.
- Every binary also carries the commit it was built from:
  `rainshadow --version` prints `rainshadow 0.2.17 (3f9c2a1b0)`.
- `scripts/version.sh --hash` prints both for a checkout. Builds without git history, such as
  Docker and Homebrew, take them from `RAINSHADOW_VERSION` and `RAINSHADOW_GIT_HASH`.

Every push to `main` is a release. GitHub Actions does the following:

| Workflow | Output |
|---|---|
| `images.yml` | Runs the server-side tests, then publishes the server and push relay images to GHCR, tagged `X.Y.Z`, `X.Y`, and `latest`. |
| `desktop.yml` | Builds the desktop app and publishes GitHub release `vX.Y.Z` with a universal macOS `.dmg` and `.zip` (`SHA256SUMS`), a Windows installer and `.msi` (`SHA256SUMS-windows`), and a Linux AppImage and `.deb` (`SHA256SUMS-linux-desktop`). |
| `android.yml` | Builds the APK and attaches it to the same release, once a release key exists. |
| `linux.yml` | Builds static `rainshadow`, `rainshadow-server` and `rainshadow-hook` binaries for x86_64 and aarch64 Linux and attaches the tarballs and `SHA256SUMS-linux` to the same release. |
| `ios-testflight.yml` | Tests the iOS bridge, then uploads a build to TestFlight, once signing secrets exist. |
| `wiki.yml` | Publishes the `wiki/` directory to this wiki. |
| `notify.yml` | Posts pull requests and finished builds to a rainshadow channel through a [webhook](Webhooks), when the `TFOS_RAINSHADOW_CI_HOOK` secret holds a hook link. |

Release notes by minor version are in
[`CHANGELOG.md`](https://github.com/vfilby/rainshadow/blob/main/CHANGELOG.md).

## Edit the documentation

The wiki's source is the `wiki/` directory in the repository. Edit the files there and merge to
`main`; the `wiki.yml` workflow publishes them. Edits made in the wiki's web editor are
overwritten by the next publish.

All writing for rainshadow follows the
[Google developer documentation style guide](https://developers.google.com/style). In short:

- Write in second person, present tense, and active voice.
- Use sentence case for headings. Start task headings with a verb, such as "Create a network".
- Write procedures as numbered steps, one action per step.
- Put interface labels in **bold** and commands, file names, and code in `code font`.
- Avoid Latin abbreviations, and words such as "simply", "just", and "easy".

The `README.md` is a short introduction with links to this wiki. Put new documentation here, not
in the README.
