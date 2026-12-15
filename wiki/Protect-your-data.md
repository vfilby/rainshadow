# Protect your data

This page explains how rainshadow protects the messages and keys stored on your devices,
and how to set a passcode, use Touch ID, Face ID, or fingerprint unlock, change or remove
encryption, and erase a device. It's for everyone using rainshadow.

End-to-end encryption protects your messages on the way and on the server. This page is
about the copy on your own device: your keys, your network memberships, your history, and
files you sent or opened.

## How encryption at rest works

Every client encrypts its data directory with a random data key. Your passcode, and
optionally your Touch ID, Face ID, or fingerprint, unlocks that key. Nothing connects to a
server or checks for messages until you unlock.

| Client | Encryption at rest | Unlock options |
|---|---|---|
| Desktop app | On by default; you can decline on first run | Passcode, Touch ID (signed builds only) |
| Terminal client | On by default; you can decline on first run | Passcode, typed or from a password manager |
| iOS app | Always on | Passcode, Face ID |
| Android app | On by default; you can decline on first run or remove the passcode later | Passcode, fingerprint or face |

Passcodes are at least 8 characters. Each passcode guess takes noticeable work, which
slows down anyone trying to guess it. The phone apps also wait longer after each of three
wrong guesses, up to a minute.

**Caution:** There's no recovery. If you forget your passcode and can't use biometric
unlock, your data on that device is gone. Keep your passcode in a password manager.

## Desktop app

### Set up encryption on first run

On first run, the app asks you to choose a passcode before it writes anything. Enter it
twice, optionally select **Unlock with Touch ID too**, and click **Encrypt and continue**.
After that, the app asks for the passcode or Touch ID every time it starts.

To skip encryption, click **Continue without encryption**. Your data is then stored in
files that only your macOS user can read, but anyone with your disk or a backup can read
them.

### Change encryption settings

Open **rainshadow** > **Settings** (<kbd>Command</kbd>+<kbd>,</kbd>) and go to
**Encryption on this Mac**:

| To | Click |
|---|---|
| Encrypt an unencrypted data directory | **Encrypt with a passcode…** |
| Change the passcode | **Change passcode…** |
| Turn Touch ID unlock on or off | **Unlock with Touch ID** |
| Go back to unencrypted files | **Decrypt…** |

Changing the passcode or Touch ID doesn't rewrite your data, only the wrapped key.

Touch ID needs an app signed by a registered Apple developer. Builds without that signing
say that Touch ID isn't available. The passcode always works as a fallback. Adding or
removing a fingerprint in macOS turns off Touch ID unlock for rainshadow until you set it
up again.

## Terminal client

On first run, the terminal client asks for a new passcode twice. After that, it asks for
the passcode at every start, without showing what you type.

| To | Run |
|---|---|
| Start and unlock with a typed passcode | `rainshadow` |
| Read the passcode from a password manager | `rainshadow --passcode-cmd "op read op://Private/rainshadow/password"` |
| Set the first passcode from a command | `rainshadow --new-passcode-cmd "<command>"` |
| Skip encryption on first run | `rainshadow --no-encrypt` |
| Encrypt an existing unencrypted data directory | `rainshadow --encrypt` |
| Change the passcode | `rainshadow --change-passcode` |
| Go back to unencrypted files | `rainshadow --decrypt` |

`--encrypt`, `--change-passcode`, and `--decrypt` do their job and exit. The command given
to `--passcode-cmd` or `--new-passcode-cmd` runs with `sh -c`; its output, minus one
trailing newline, is the passcode. For example, you can use `op read …` for 1Password or
`security find-generic-password -w …` for the macOS Keychain. rainshadow never takes a
passcode from the command line or an environment variable directly.

The desktop app and the terminal client share one data directory by default, so they share
one passcode. See [Desktop app](Desktop-app#data-directory).

## iOS and Android apps

The iOS app always encrypts: on first run, you choose a passcode before anything is written.
The Android app asks for one too, and also offers **Continue without a passcode**. Without
one, your data is stored in files only the app can read while the phone is unlocked,
protected by the phone's screen lock alone, and the app doesn't lock. To add a passcode
later, tap **Set a passcode…** in Settings; to drop it, tap **Remove passcode…** and enter
the current one.

### Lock and unlock

With a passcode, the app locks whenever it leaves the foreground: when you go to the home
screen, switch apps, or turn off the screen. Locking shuts down rainshadow's core and drops
every decrypted message and image from memory. To unlock, use your passcode or biometrics.

On Android, opening a system screen on purpose, such as the photo picker or the share
sheet, waits up to two minutes for you to come back before it locks.

To lock right away, tap **Lock now** in Settings.

### Use Face ID or fingerprint unlock

- iOS: in Settings, turn on **Unlock with Face ID**.
- Android: in Settings, turn on **Unlock with fingerprint or face**. The setup screen offers
  it, and the app asks once more after a passcode unlock when the phone can do it.

Enrolling a new face or fingerprint on the device turns off biometric unlock for
rainshadow, so someone who adds their own fingerprint can't unlock it. The passcode always
works.

### Change the passcode

In Settings, tap **Change passcode**.

### Erase the app's data

To remove your identity, keys, networks, and history from a phone, do the following:

1. In Settings, tap **Erase everything on this iPhone…** or
   **Erase everything on this device…**.
2. Enter your passcode, if the device has one.
3. Tap **Erase everything**.

**Caution:** Erasing can't be undone. If this was your only device on a network, you're
no longer on it.

### Other protections on phones

- On iOS, the app switcher shows a cover instead of your messages.
- On Android, screenshots are allowed, so you can send someone a picture of an error. To
  block screenshots and screen recordings, and blank the app switcher card, turn on
  **Block screenshots** under **Privacy** in Settings. iOS can't block screenshots.
- The app's data is excluded from cloud backups and device-to-device transfers.
- The iOS app refuses third-party keyboards. The Android app asks keyboards not to learn
  from what you type.

## What encryption at rest doesn't cover

- **Old unencrypted copies.** If you turn on encryption after using rainshadow without it,
  the old unencrypted files can survive in Time Machine backups, APFS snapshots, other
  backups, or synced copies of the data directory. Check and delete those yourself.
- **File sizes and counts.** Someone with your disk can see how many history files you
  have, how big they are, and when they changed, but not what's in them.
- **Someone who can write to your files.** Encryption keeps your data confidential. It
  doesn't stop someone with write access to your home directory from replacing files with
  older copies.
- **Memory while unlocked.** While rainshadow is unlocked, keys and messages are in memory.
  The phone apps pass your passcode to the core as bytes and wipe them after use, but the
  passcode field itself holds what you type as text that the app can't wipe.
- **Notifications.** Notification text is stored by the operating system. See
  [Notifications](Notifications).

## Related pages

- [Multiple devices](Multiple-devices)
- [Troubleshooting](Troubleshooting)
- [Security deep dive](Security-deep-dive)
