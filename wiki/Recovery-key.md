# Recovery key

This page explains the recovery key: what it protects you from, how to set it up, and how to
use it when a device is lost or stolen. It's for anyone who uses rainshadow, and especially
for anyone who uses it on more than one device.

## Why you want one

Each of your devices is you in full: it can send as you, invite people, link another device,
and, without a recovery key, remove your other devices. That leaves two problems:

- **A stolen, unlocked device** can remove your other devices and keep your identity, with no
  way back for you.
- **Losing every device** loses the identity. An op can invite you again, but as a new member
  with a new key, and your old nick and place are gone.

The recovery key fixes both. It is 32 characters, shown once when you make it, that outrank
your devices:

- With **gating** on (the default), one of your devices can't remove another without the key.
  A thief holding your phone can't lock you out.
- With a **recovery link** from anyone on a network, the key brings your identity back on a
  new device: same nick, same channels, same op status. The moment that happens, every other
  device you had on that network is removed, including the thief's.

Nothing stores the key: not your devices, not the server. You write it down.

## Set it up

rainshadow asks you to set one up the first time you create or join a network: the network
buffer suggests it, the phone apps open their recovery screen once, and the desktop app shows
a reminder. To stop the reminder on a device, enter `/recovery skip`, or tap **Don't ask
again** on a phone. You can still set one up any time. A device you link to yourself isn't
asked, because your account's key covers it.

Run the following on any of your devices, or open Settings → Recovery in the desktop or
phone apps:

```text
/recovery setup
```

The app shows the key once, like this:

```text
7X3K-M9PQ-2RTV-8WZA-4BCD-EFGH-J5N6-0S1Y
```

Write it down and keep it somewhere safe, or put it in a password manager that isn't only on
that device. The key is checked for typos when you type it, and `O`, `I` and `L` are read as
`0` and `1`, so handwriting is fine.

Over the next minute each network you're on is **bound** to the key. `/recovery status` shows
which networks are protected. A network is bound only after everyone on it has updated to a
rainshadow that knows about recovery; until then the status names who hasn't.

Your other devices learn about the key on their own and bind new networks to it. You never
type the key on them unless you need to use it.

## Remove a device with gating on

With gating on, `/device remove` asks for the key:

```text
/device remove old-phone --key 7X3K-M9PQ-2RTV-8WZA-4BCD-EFGH-J5N6-0S1Y
```

The desktop and phone apps ask for the key in a dialog instead. The key stays in memory for
ten minutes, so a removal that spans several networks asks once; `/recovery forget` drops it
sooner.

Leaving a network with `/network leave` while your other devices are on it also asks for the
key: your devices are removed by you, not told to leave by a device that might be stolen.

To turn gating off, run `/recovery gating off` (with the key, where networks are already
bound). Recovering always turns it back on.

## Take your identity back

If you lost every device, or someone has one of them:

1. Ask anyone on the network (not only an op) to make you a recovery link. They run
   `/recovery link <your nick>`, or open your member card and choose **Make a recovery link**.
   The link works once, for 7 days, and only with your key.
2. On your new device, use the link with your key:

   ```text
   /network recover <link> <your nick> --key <recovery key>
   ```

   In the desktop and phone apps, paste the link into **Join a network**; it asks for the nick
   you had and the key.
3. The device that made the link admits you when it's online. In the same step it removes
   every other device you had there. You're yourself again, with gating on.

Each network takes its own link. Your message history isn't recovered; new messages arrive
as usual. Your old devices, if you still have them, show that the identity was recovered
elsewhere and can be linked again as new devices.

## Replace the key

If the key may have been seen, run the following with the old key:

```text
/recovery rotate --key <old recovery key>
```

The app shows a new key once. Every bound network gets a new binding, and the old key stops
working as the bindings land.

A lost recovery key can't be replaced: making a new one needs the old one. Without it, a lost
or stolen device is handled as before, by your other devices.

## What others see

Everyone on a network sees that you set up recovery (your binding is in the network's log),
when you recover, and which devices were removed. Nobody learns the key. Different networks
can't be matched to each other through it: each network has its own binding, and the sealed
part says nothing about the key it's sealed to.

The server sees a recovery link as it sees an invite: a key with a 7-day lifetime and a few
sealed messages. It never sees the recovery key, the account key, or who recovered.

## What a stolen device can still do

Until you recover or remove it, a stolen unlocked device can read and send as you, link a
device (which the recovery removes), and, if you're an op, de-op you or kick others. No key
can stop that: an unlocked device holds your keys. Set a passcode so a stolen device is
locked; see [Protect your data](Protect-your-data).

## Commands

| Command | Description |
|---|---|
| `/recovery setup` | Make the recovery key and show it once. |
| `/recovery status` | Show whether recovery is set up and which networks are protected. Alias: `/recovery`. |
| `/recovery gating on\|off [--key <key>]` | Whether removing one of your devices asks for the key. |
| `/recovery link <nick>` | Make a recovery link for a member who lost every device. |
| `/recovery rotate --key <old key>` | Replace the key. |
| `/recovery forget` | Drop the key held in memory since you typed it. |
| `/recovery skip` | Stop suggesting a recovery key on this device. |
| `/network recover [<link>] <nick> [--key <key>]` | On a new device, take your identity back. |

For the design, see SPEC.md §3.3 in the repository.
