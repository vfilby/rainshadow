# Android app

This page describes the rainshadow app for Android phones and tablets: getting in,
locking, biometric unlock, notifications, QR codes, files, and what isn't available yet. It's for people
who use rainshadow on Android. The app needs Android 7.0 or later and doesn't use Google
Play services, so it also runs on phones without them, such as GrapheneOS or LineageOS. To
install it, see [Getting started](Getting-started#android-app).

The Android app is a proof of concept. It runs the same core as the other clients and is
fully compatible with them. On tablets, foldables, and wide landscape screens, it shows
the list and the conversation side by side.

## Get in

1. Open the app and tap **Get started**.
2. Choose a passcode of at least 8 characters and enter it twice, or tap **Continue without
   a passcode**. Without one, your data is protected by your phone's screen lock only, and
   the app stays open when you leave it. You can set a passcode later in Settings.
3. Tap **Create a network** if you have a creation link, or **Join a network** if you have
   an invite link or a device link.
4. Tap **Scan QR** to scan the link from another screen, or paste it. Android asks for
   camera permission the first time.

For the full steps, see [Getting started](Getting-started).

## Lock and unlock

With a passcode, the app locks whenever it leaves the foreground: when you go to the home
screen, switch apps, or turn off the screen. If you open a system screen from the app on
purpose, such as the photo picker, the share sheet, or a camera permission prompt, it waits
up to two minutes for you to come back, then locks.

- Biometric unlock saves typing the passcode each time. The setup screen offers it, and the
  app asks once more after a passcode unlock if the phone can do it. To turn it on or off
  later, open **Settings** and use **Unlock with fingerprint or face**. It needs a strong
  biometric (a fingerprint, or face unlock that Android rates as strong), and enrolling a new
  fingerprint or face turns it off.
- To lock right away, tap **Lock now** in Settings.
- To change the passcode, tap **Change passcode** in Settings.
- To go without a passcode, tap **Remove passcode…** in Settings and enter the current one.
  To add one later, tap **Set a passcode…**.

Without a passcode, the app doesn't lock, and your data is protected by your phone's screen
lock only. Biometric unlock isn't offered, because there is nothing to unlock.

For details, see [Protect your data](Protect-your-data#ios-and-android-apps).

## Screenshots

Screenshots and screen recordings are allowed, so you can send someone a screenshot of an
error. To block them, open **Settings** and turn on **Block screenshots** under **Privacy**;
the app switcher then shows a blank card too. Blocking only stops this phone's own
screenshots, not another camera.

## Network notices and commands

Each network has a **Network** row above its channels. It shows what the network and its
server have to say: who joined, invites accepted, your other devices, history sent between
them, and problems the app ran into. Nothing there counts as unread.

Commands work in that row as in any conversation, and it's the place for the ones that
aren't about a channel, such as `/nick`, `/network invite`, `/device list` and `/join #name`.
Plain text isn't sent from there. Tap the title or **Details** for the network's details.
See [Command reference](Command-reference).

## Scan and share links

- To invite someone, open the network's menu and tap **Invite someone**. Show them the QR
  code, or copy or share the link.
- To add another of your devices, open the network's details and tap
  **Add another device**. When the new device shows a 6-digit code, type it in that sheet.
  See [Multiple devices](Multiple-devices).

Copied links are marked sensitive, so Android 13 and later hides them from clipboard
previews and keyboard suggestions. Invite and device links are cleared from the clipboard
after two minutes. The app reads the clipboard only when you tap **Paste**. Other apps
can't open rainshadow links in the app.

## Send and save files

- To share a photo or file, tap **Attach** in a conversation. Photos are re-encoded before
  sending, which removes location and camera data.
- To keep a received file, use **Save**, which asks where to put it, or **Share**, which
  hands a temporary copy to the app you choose. rainshadow itself never opens a received
  file.

## Read and act on messages

Touch and hold a message to reply in its thread, react, edit your own message, copy its
text, or mark it unread from there. Links in messages are shown but never opened.

## Updates

The app checks GitHub for a newer release after you unlock it, when you come back to it, and
every 6 hours while it stays unlocked. When there is one, it shows a banner that opens the
release page. Download the new APK and open it to update. To stop checking, turn off
**Check for updates** in Settings. Settings > About shows the app's version and the newest
release.

Every release publishes the apps and the server under one version number, so the same check
tells you when a server is behind. **Network details** shows the server's version. When a
newer release is out, an info icon appears beside the network's name on the home screen, and
Network details says which release the server should move to. Only the server's operator can
update it; until they do, everything keeps working.

## Erase the app's data

To remove everything from the device, tap **Erase everything on this device…** in Settings
and enter your passcode, if you have one. This can't be undone.

## Notifications

The app can wake you for mentions, direct messages and invitations even when it's closed,
through a UnifiedPush app on your phone such as ntfy. Turn it on in **Settings** >
**Notifications**. For the choices and what they reveal, see
[Notifications](Notifications#android-app).

## What's not in the Android app yet

- **Notifications without a UnifiedPush app.** rainshadow doesn't use Google Play services,
  so it needs an app such as ntfy to deliver notifications.
- The Catch-up screen, search, highlight words, and following threads. **For you** is
  available.
- Commands that take a message ID, such as `/reply`, `/edit`, `/react`, and `/why`. Touch
  and hold the message instead.

You can't copy an existing identity to the device. Link it as another device instead.

## Related pages

- [Getting started](Getting-started)
- [iOS app](iOS-app)
- [Notifications](Notifications)
- [Build from source](Build-from-source)
