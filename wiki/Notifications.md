# Notifications

This page explains how notifications work in each rainshadow client, how to set them up,
and what turning them on reveals. It's for everyone using rainshadow.

| Client | Notifications |
|---|---|
| Desktop app | System notifications (macOS, Windows, Linux) while the app is running, even when its window is hidden or minimised |
| iOS app | Push notifications through a push relay, even when the app is closed |
| Android app | Push notifications through a push relay and a UnifiedPush app on your phone, even when rainshadow is closed |
| Terminal client | A terminal bell on mentions, while the client is running |

## Desktop app

The desktop app notifies you about what's for you: direct messages, mentions, replies, and
new replies in threads you follow. It doesn't notify you about the conversation you're
looking at. The Dock icon shows a count of unread mentions and direct message lines.

To set up notifications, do the following:

1. Choose **rainshadow** > **Settings** (<kbd>Command</kbd>+<kbd>,</kbd>).
2. Under **notifications**, select **Notify me about what's for you**.
3. Under **What notifications show**, choose one of the following:

   | Option | Shows |
   |---|---|
   | **Name only** (default) | Who and where, for example "tahlequah in #general". Never the text. |
   | **Name and text** | Also the message text. |
   | **Nothing** | Only that there's a new message. |

macOS asks for permission the first time the app shows a notification. To change that
permission later, open **System Settings** > **Notifications** > **rainshadow**.

**Caution:** Notifications live outside rainshadow's encryption. macOS keeps them in
Notification Center and can show them on the lock screen and on mirrored devices. Choose
**Name and text** only if that's acceptable to you.

To change how loud one conversation is, see
[Set how loud a conversation is](Messages-threads-and-files#set-how-loud-a-conversation-is).

## iOS app

Notifications on iOS are off until you turn them on. When they're on, other members' apps
ask a push relay to wake your iPhone when they write to you. The rainshadow server isn't
involved.

To turn on notifications, do the following:

1. Open **Settings** in the app.
2. Under **Notifications**, turn on **Notifications**.
3. Allow notifications when iOS asks.
4. In **Notify me about**, choose **Mentions and direct messages** (the default) or
   **Every message**.
5. In **Lock screen shows**, choose one of the following:

   | Option | Shows |
   |---|---|
   | **Only that something happened** (default) | "New activity". Nothing about the network, channel, or sender. |
   | **Network, channel and who** | Where the message is and who sent it. |
   | **The message itself** | Also the message text, up to 300 bytes. |

You're always notified when someone invites you to a channel or direct message.

To silence one conversation on this iPhone, open its details and set its notify level to
**Quiet**. The other members' apps then can't wake this phone for that conversation until
you set the level back. Notify levels are kept per device, so this doesn't change your
other devices.

What the lock screen holds depends on the **Lock screen shows** setting. With **Only that
something happened**, there is one rainshadow entry, and it counts the messages that
arrived since you last opened the app. With the other two options, each message is its own
entry, grouped by conversation.

Bursts come through whole. Each member can wake your iPhone up to 20 times a minute per
conversation. Past that, their wake-ups in that conversation pause for a minute, and the
last notification says that more messages are waiting. One member's wake-ups can't hold
back or replace another's. The iPhone as a whole takes up to 60 message notifications a
minute across all conversations before the same pause. If one person keeps waking your
phone, enter `/notify block <nick>` in that conversation. Their devices can no longer wake
this phone there, and they aren't told. Everyone else still can. `/notify unblock <nick>`
undoes it.

Opening the app after a notification fetches the messages. The app doesn't fetch in the
background, because it locks when it leaves the foreground.

If the app says notifications aren't in this build, the build wasn't set up with a push
relay.

**Caution:** With **Network, channel and who** or **The message itself**, notification
text lives outside rainshadow's encryption: iOS keeps it in Notification Center and can show
it on the lock screen. A preview is shown only when a member of that conversation signed
it, with the names your app knows them by; anything else shows as plain activity. Previews
older than an hour are never shown, so the push relay can't show you an old message as new.

## Android app

Notifications on Android are off until you turn them on. Delivery goes through a
**UnifiedPush** app on your phone: an app such as [ntfy](https://ntfy.sh), Sunup or NextPush
that keeps one connection to a push server of its (or your) choosing and hands messages to
the apps that registered with it. rainshadow doesn't use Google Play services, so it needs
one of these. If none is installed, the switch tells you.

To turn on notifications, do the following:

1. Install a UnifiedPush app if you don't have one. ntfy from F-Droid or the Play Store
   works as it comes.
2. Open **Settings** in rainshadow.
3. Under **Notifications**, turn on **Notifications**.
4. Allow notifications when Android asks (Android 13 and later).
5. If more than one UnifiedPush app is installed, pick one.
6. In **Notify me about**, choose **Mentions and direct messages** (the default) or
   **Every message**.
7. In **Notifications show**, choose one of the following:

   | Option | Shows |
   |---|---|
   | **Only that something happened** (default) | "New activity". Nothing about the network, channel, or sender. |
   | **Network, channel and who** | Where the message is and who sent it. |
   | **The message itself** | Also the message text, up to 300 bytes. |

**Delivered by** shows the UnifiedPush app in use. **Choose another app…** appears when
several are installed. Until the app hands over an address, Settings says it's waiting;
until the other members have your new settings, that it's telling them.

Everything else works as on iOS: you're always notified of invitations; **Quiet** on a
conversation stops its wake-ups for this phone; `/notify block <nick>` and `/notify unblock
<nick>` take one member's wake-ups away and give them back; bursts come through whole with
the same limits; opening the app fetches the messages, and it doesn't fetch in the
background because it locks when it leaves the foreground. With **Only that something
happened**, one entry counts the messages since you last opened the app; with the other
options each message is its own entry, grouped by conversation.

If Settings says notifications aren't in this build, the build wasn't set up with a push
relay.

**Caution:** As on iOS, with **Network, channel and who** or **The message itself** the
notification text lives outside rainshadow's encryption, in Android's notification shade.
Your UnifiedPush app and its server see when your phone is woken and from where (the push
relay), never what was said or where. They can't read the notification: it's encrypted to
your phone, and only rainshadow can open it.

## Terminal client

The terminal client rings the terminal bell on mentions. To change it, enter
`/set bell <value>`, where the value is `both`, `audible`, `visual`, or `off`.

## What notifications reveal

The server learns nothing new when you turn on notifications. Others learn a little:

- Members of each conversation can see that you have notifications on there, and your
  settings.
- The push relay, and Apple (iPhone) or your UnifiedPush app's server (Android), see when
  your phone is woken. They never see the message, the conversation, or the server.
- Someone who could combine the push relay's view with the server's view could work out
  which devices are in conversations together.

If that matters to you, leave notifications off. For details, see the
[Security deep dive](Security-deep-dive).

## Related pages

- [Messages, threads, and files](Messages-threads-and-files)
- [iOS app](iOS-app)
- [Android app](Android-app)
