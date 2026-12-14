# iOS app

This page describes the rainshadow app for iPhone and iPad: getting in, locking, Face ID,
QR codes, files, and notifications. It's for people who use rainshadow on iOS. The app
needs iOS 17 or later. To get it, see [Getting started](Getting-started#iphone-and-ipad-app).

The iOS app is a proof of concept. It runs the same core as the desktop app and the
terminal client, so it's fully compatible with them, but some features aren't in its
interface yet. See [What's not in the iOS app yet](#whats-not-in-the-ios-app-yet).

## Get in

1. Open the app and tap **Get started**.
2. Choose a passcode of at least 8 characters, and enter it twice.
3. Tap **Create a network** if you have a creation link, or **Join a network** if you have
   an invite link or a device link.
4. Tap **Scan QR** to scan the link from another screen, or paste it.

For the full steps, see [Getting started](Getting-started).

## Lock and unlock

The app locks whenever it leaves the foreground. To unlock, use Face ID or your passcode.
While the app isn't active, the app switcher shows a cover instead of your messages.

- To turn on Face ID, open **Settings** and turn on **Unlock with Face ID**.
- To lock right away, tap **Lock now** in Settings.
- To change the passcode, tap **Change passcode** in Settings.

For details, see [Protect your data](Protect-your-data#ios-and-android-apps).

## Network notices and commands

Each network has a **Network** row above its channels. It shows what the network and its
server have to say: who joined, invites accepted, your other devices, history sent between
them, and problems the app ran into. Nothing there counts as unread.

Commands work in that row as in any conversation, and it's the place for the ones that
aren't about a channel, such as `/nick`, `/network invite`, `/device list` and `/join #name`.
Plain text isn't sent from there. Tap the title or **Details** for the network's details.
See [Command reference](Command-reference).

## Scan and share links

The app scans QR codes with the camera, on the device. It only accepts `rainshadow://`
codes.

- To invite someone, open the network's actions and tap **Invite someone**. Show them the
  QR code, or copy or share the link.
- To add another of your devices, enter `/device link` in a conversation on that network.
  When the new device shows a 6-digit code, type it in the **Add another device** sheet. See
  [Multiple devices](Multiple-devices).

Links you copy stay on this device: they don't go to Universal Clipboard, and they're
cleared after two minutes. The app reads the clipboard only when you tap a paste button.
Other apps can't open rainshadow links in the app.

## Send and save files

- To share a photo or file, tap **Attach** in a conversation. Photos are re-encoded before
  sending, which removes location and camera data.
- To save or open a received file, tap it and choose where it goes with the share sheet.
  rainshadow itself never opens a received file.

## Read and act on messages

Touch and hold a message to reply in its thread, react, edit your own message, copy its
text, or mark it unread from there. Links in messages are shown but never opened. If a
link's label differs from its URL, the URL is shown.

## Notifications

Notifications are off until you turn them on in Settings. See
[Notifications](Notifications#ios-app).

## Updates

New builds arrive through TestFlight. The app also checks GitHub for the newest release after
you unlock it, when you come back to it, and every 6 hours while it stays unlocked, and shows
a banner with an **Open** button for TestFlight when this build is behind. To stop checking,
turn off **Check for updates** in Settings. Settings > About shows the app's version and the
newest release.

Every release publishes the apps and the server under one version number, so the same check
tells you when a server is behind. **Network details** shows the server's version. When a
newer release is out, an info icon appears beside the network's name on the home screen, and
Network details says which release the server should move to. Only the server's operator can
update it; until they do, everything keeps working.

## Erase the app's data

To remove everything from this iPhone, tap **Erase everything on this iPhone…** in
Settings and enter your passcode. This can't be undone.

## What's not in the iOS app yet

These work in the desktop app and the terminal client, but not yet in the iOS app's
interface:

- The Catch-up screen. **For you** is available.
- Search and highlight words.
- Renaming or grouping channels from the interface. The slash commands work.

Also note the following:

- Messages are fetched only while the app is open and unlocked.
- You can't copy an existing desktop identity to the phone. Link the phone as another
  device instead.
- iOS can't block screenshots or screen recordings.

## Related pages

- [Getting started](Getting-started)
- [Android app](Android-app)
- [Build from source](Build-from-source)
