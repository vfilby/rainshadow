# Multiple devices

This page explains how to use the same rainshadow identity on several devices, such as a
desktop, a laptop, and a phone, and how to remove a device you lost. It's for anyone who
uses rainshadow on more than one device.

On each network, you're one person: one nick, one op status, and one entry in each member
list. Each of your devices has its own keys behind that identity, so devices never share
secrets.

## How devices work together

After you link a device, your devices stay in step:

- When you join or create a network on one device, your other devices join it too. A device
  you link gets every network you're on.
- When you join or create a channel or open a direct message on one device, your other
  devices are brought in too.
- When someone invites you to a channel, all your devices get it.
- What you send from one device shows as yours on all of them.
- Reading on one device marks messages read on the others, including threads you follow.
- When you leave a channel or the network on one device, your other devices leave too.

A device doesn't need to be online for this. It catches up the next time it runs. Joining a
network can take a few minutes longer than the rest, because your devices exchange keys for
it first; neither device needs to be online at the same time as the other.

You link a device once. On a network where someone hasn't updated rainshadow yet, your other
devices wait until they have.

## Before you begin

- One of your devices must already be on the network.
- Everyone on the network where you make the link must run a rainshadow release that
  supports several devices. If someone hasn't updated yet, linking is refused and the error
  names them. This prevents older clients from dropping off the network.

## Link a new device

A device link works once and expires after 30 minutes. Keep the existing device's app open
until the new device is in and its history has been sent: once you confirm the new device's
code, the existing device admits it, then uploads your recent history for it one network at a
time, and its screen says when that is done.

The link alone adds nobody. The new device shows a 6-digit code, and you type that code on the
existing device to let it in. If someone else gets hold of your link and uses it, their
device shows a different code, so they can't get in unless you type theirs.

**Caution:** Keep the link between your own devices, and type only the code that your new
device shows. If the existing device says a device asks to be added and you didn't just add
one, don't type any code: your link has leaked, and it stops working after 30 minutes.

To link a device, do the following:

1. On a device that's already on the network, start the link:
   - Desktop or iOS: in any conversation on that network, enter `/device link`.
   - Android: in the network's details, tap **Add another device**, or enter
     `/device link`.
   - Terminal: enter `/device link`. The link is copied to the clipboard.

   The desktop, iOS, and Android apps show the link as a QR code, with a button to copy it.
2. On the new device, use the link:
   - iOS or Android: tap **Join a network**, then tap **Scan QR** and scan the code, or
     paste the link.
   - Desktop: paste the link on the first-run screen, or into **File** > **Join**.
   - Terminal: enter `/device add <link>`, or `/device add` to read the link from the
     clipboard.
3. On the new device, check that **Your other device's fingerprint** matches the
   fingerprint shown on your existing device.
4. Wait for the new device to show a 6-digit code. It appears once your existing device has
   seen the request:
   - Desktop: in the waiting screen and under **Waiting to be let in** in the sidebar.
   - iOS or Android: on the home screen, next to the pending join.
   - Terminal: in the status buffer, and in `/network pending`.
5. On the existing device, type the code:
   - Desktop, iOS, or Android: in the **Add another device** sheet, enter the code and
     select **Let it in**.
   - Any client: enter `/device confirm <code>`. Spaces and dashes are ignored.

The new device joins with your nick, your channels and direct messages, and the last 7 days
of history from the linking device. Your other networks follow, each with its own channels
and history.

While that history is going out, the existing device shows **Sending history…**. On the
desktop, the sheet asks before you close it or quit. If you quit anyway, the new device gets
the history the next time both devices are online. On iOS, the home screen shows a banner
from the moment the link is made until the history has been sent, and the screen stays on
meanwhile; tap the banner for the details. Closing the sheet changes nothing, but switching
apps or locking the phone locks rainshadow and pauses the upload until you come back.

If you paste a device link into the desktop's **New network** or **Join** sheet, the sheet
closes on its own once your other device has added it.

## Get more history on a new device

To fetch older history from one of your other devices, enter:

```
/device history [days]
```

The default is 30 days, and you can ask for up to 3650. All your other devices are asked,
and whichever is open and online answers first. Lines you already have are skipped.

Notices in the conversation where you entered the command show how the request is going:
which devices were asked, a note if none has answered after 2 minutes, and then how many
messages arrived and from which device, or that nothing new did.

## Name your devices

Until you name it, each device goes by a made-up name worked out from its key, such as
`amber-heron`. Everyone on the network sees the same made-up name, next to the device's
fingerprint.

To give the current device your own name, enter `/device name <name>`, for example
`/device name laptop`. Names are 1 to 40 characters long. Only your own devices see the
names you give; other members keep seeing the made-up name.

**Note:** A made-up name is a label, not a check. Anyone can make a key with a given
made-up name. Only the fingerprint identifies a device.

## List your devices

To list your devices on the current network, enter `/device list`. The desktop device link
sheet also lists them.

## Remove a device

To remove a device you lost, sold, or no longer use, enter the following on one of your
other devices:

```
/device remove <name or fingerprint>
```

You can use the device's name, in any case, or 8 or more hexadecimal characters of its
fingerprint.

The device is removed from every network you're on. Each network's keys change, so the
removed device can't read anything new or write to any of them, and it's taken out of every
channel and direct message.

A removed device can be linked again later with a new `/device link`. It comes back as a new
device, with a new fingerprint and a made-up name, and your networks follow it as for any
new device.

If you run `/device remove` for the device you're using, only that device leaves the
network.

**Caution:** Until you remove it, a lost device that's unlocked can act as you in full:
send messages, invite people, link more devices, and, unless you have a
[recovery key](Recovery-key) with gating on, remove your other devices. Remove a lost device
as soon as you can; with gating on, `/device remove` asks for the key. Encryption at rest
protects a locked device; see [Protect your data](Protect-your-data). If you lose every
device, the recovery key brings your identity back.

## What other members see

- Everyone on the network sees how many devices you have, their fingerprints and made-up
  names, and when you add or remove one. The network shows a notice such as
  `tahlequah added a device: amber-heron (fingerprint …)`.
- Your identity fingerprint changes when you add or remove a device. People who compared
  fingerprints with you see that it changed. See [Verify identities](Verify-identities).
- The server can see that the same mailboxes are checked from several places, so it can
  tell that your devices belong together. It can't see who you are.

## Related pages

- [Verify identities](Verify-identities)
- [Protect your data](Protect-your-data)
- [Command reference](Command-reference)
