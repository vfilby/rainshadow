# rainshadow for Android

A native Kotlin + Jetpack Compose app for phones and tablets (Android 7.0+), on the same
Rust core as the TUI, the desktop app and the iOS app. No web view, no Google Play services,
no analytics. Sideloaded: every build on `main` is an APK on the GitHub release.

```
Compose UI (apps/rainshadow-android)
   │  JSON args / DTOs, file bytes                    ← display data only
   ▼
rainshadow-ffi (crates/rainshadow-ffi, cdylib)        JNI: Native.init, Native.call (src/jni.rs)
   │  same methods and argument names as the iOS app and the desktop bridge
   ▼
rainshadow-core (MLS / X-Wing, mailboxes, outbox, at-rest encryption)
```

Keys, MLS state and passcodes stay in Rust; Kotlin sees the display DTOs
(`crates/rainshadow-dto`). The screens follow the iOS app one for one (`app/src/main/java/
com/eff3/rainshadow/ui`), with a list and a conversation side by side on tablets, foldables
and landscape screens 720 dp and wider.

## Build and run

Needs JDK 17+, the Android SDK with an NDK (`just doctor` checks), and the repo's pinned
Rust toolchain. Gradle builds the Rust core first (`scripts/build-rust.sh`, always
optimized), for every ABI unless told otherwise:

```sh
just android                 # debug APK, arm64-v8a only (phones, Apple-silicon emulators)
just android-run             # … and install and start it on the connected device / emulator
just android-release         # release APK, all ABIs, R8-minified, signed with the debug key
```

or `./gradlew assembleDebug -PrustAbis=arm64-v8a` here. The debug build is
`com.eff3.rainshadow.debug`, so it installs next to a released one.

A server to talk to: from the repo root, `scripts/demo.sh` prints a creation link. On an
emulator, plain HTTP is only allowed to loopback, so forward the port first
(`adb reverse tcp:7878 tcp:7878`) and use `http://127.0.0.1:7878` links. In the app: Get
started → passcode → Create a network → paste the link (or Scan QR).

Screenshots and screen recordings are blocked (see below). For a debug build, turn it off in
Settings → Privacy.

## Releases

`.github/workflows/android.yml` builds the APK on every push to `main` that touches the app
or the crates it links, and attaches `rainshadow-X.Y.Z-android.apk` to the GitHub release
`vX.Y.Z` (the same release as the desktop app built from that commit). The version is
`scripts/version.sh`; the version code is the commit count, so each APK installs over the
previous one. The app checks GitHub for a newer release every few hours while unlocked
(Settings → Updates) and shows a banner that opens the release page.

Installing: download the APK on the device and open it; Android asks once to allow installs
from the browser or file manager. Check the signer against the certificate SHA-256 in the
release notes (`apksigner verify --print-certs`, or the AppVerifier app).

### The release key (one-time)

Updates only install over an APK signed with the same key, so the release key has to exist
before the first release and must never be lost. Until it does, CI signs with a throwaway
key and keeps the APK as a workflow artifact only, with no release.

```sh
apps/rainshadow-android/scripts/release-key.sh
```

makes the keystore (`~/.config/rainshadow/android-release.p12`, EC P-256) with a random
password, prints both (put them in a password manager), offers to set the repository
secrets `ANDROID_KEYSTORE`, `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS` with `gh`, and
writes the certificate fingerprint to `release-cert.sha256`. Commit that file: CI then
refuses to publish an APK signed by any other key.

## Security model

The iOS app's model (its README, "Security model"), with Android's mechanisms:

| | |
|---|---|
| Encrypted at rest, always | First run asks for a passcode (8+ characters) before anything is written; the core makes the vault first. Argon2id (64 MiB, 3 passes). |
| Where the data lives | `no_backup/rainshadow` in the app's private storage: never in a cloud backup or a phone-to-phone transfer (`allowBackup=false`, data-extraction rules exclude everything; restored MLS state would fork groups), file-based encrypted by Android on top of the core's own encryption. |
| Fingerprint / face unlock | Optional. The core's random wrapping key is sealed with an Android Keystore AES key that needs a strong (class 3) biometric for every use, is invalidated when a fingerprint or face is enrolled, needs the device unlocked (9+), and lives in StrongBox when there is one. The sealed blob is outside the data dir; Kotlin holds the unsealed key only for the call that unlocks. The passcode always works. |
| Locks when you leave | The whole app leaving the foreground (home, another app, screen off) shuts the core down and drops the data key and every decrypted line and image. Opening a system screen on purpose (photo or file picker, share sheet, camera permission) waits up to two minutes for you to come back, then locks anyway. |
| Screenshots | `FLAG_SECURE` by default: no screenshots or recordings, and the app switcher shows a blank card (stronger than iOS, which can't block screenshots). Can be turned off in Settings → Privacy. |
| Keyboards | Android can't refuse third-party keyboards. Every text field asks the keyboard not to learn from what's typed (`IME_FLAG_NO_PERSONALIZED_LEARNING`: Gboard's incognito mode); passcode fields are password fields. |
| Clipboard | Copies are marked sensitive (hidden from clipboard previews and keyboard suggestions on Android 13+). Invite and device links are cleared after two minutes unless you've copied something else. The clipboard is read only when you tap Paste. |
| Guessing | After three wrong passcodes each try waits longer (1 s doubling to 60 s), on top of Argon2id. |
| Links | Message links are coloured but never tappable or fetched; a label that differs from its URL shows the URL. A pasted `rainshadow://` link can't be sent into a conversation by accident. |
| Photos | Re-encoded before sending, which drops EXIF/GPS. |
| Files | Received files are opened by nothing in the app: Save writes them where you pick (the system file picker), Share hands a temporary copy (deleted at the next lock) to the app you pick. Image previews stay in memory. |
| QR scanning | CameraX + ZXing on the device; only `rainshadow://` codes are accepted. Camera permission is asked when you first tap Scan. |
| No URL scheme | No intent filters: other apps can't push links into rainshadow. |
| Remote strings | Control and bidi characters are stripped in Rust before display. |
| Plain-HTTP servers | Network details warn when the server doesn't use TLS. |
| No Google services | Nothing from Google Play services: the app runs the same on de-Googled phones (GrapheneOS, LineageOS). Updates are checked against GitHub only, and can be turned off. Notifications go through a UnifiedPush app the user installs (ntfy, …), not FCM. |
| Notifications | SPEC §8.9 over UnifiedPush (`push/`): the distributor's endpoint and Web Push keys are the device's address in the wake caps; the relay posts encrypted (RFC 8291), VAPID-signed messages. What the handler needs while the app is locked (notify keys as the core handed them out, rosters, the registration, the unseen count) sits under `no_backup/notify`, sealed with a Keystore AES-GCM key that needs no user authentication (the handler runs with the screen locked), like the iOS keychain group. Kotlin never decodes the notify seeds: `Native.openPreview` takes the stored bytes and they are wiped after. |

Why Android 7.0: it's the oldest Android where a Keystore key can be invalidated by a new
fingerprint enrolment (otherwise someone who adds their own fingerprint could unlock) and
where storage is file-based encrypted. Everything else runs back to it; the 16 KB page
alignment that Android 15+ devices may need is in the native library too.

## Limits

- Notifications need a UnifiedPush app on the phone. There is no FCM path in the app (the
  relay and core take FCM addresses; adding `firebase-messaging` is a decision about carrying
  Play-services code). Messages are still fetched only while the app is open and unlocked;
  the notification is the wake-up.
- Tested on the Android 16 emulator (phone and tablet sizes) against a real server and a
  second client. Android 7–15 are covered by lint's API checks, not yet by a device run.
- Not ported yet, as on iOS: catch-up screen (For you is), search, highlights, thread
  following, `/reply` `/edit` `/react` `/why` by message prefix (long-press a message instead).
- One data dir per install; no import from another device (MLS state can't be copied safely).
