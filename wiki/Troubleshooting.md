# Troubleshooting

This page lists common problems with rainshadow clients and how to fix them. It's for
everyone using rainshadow. For server problems, see [Run a server](Run-a-server).

## The data directory is already open in another client

**Message:** "… is already open in another rainshadow client; quit it or use a different
data dir"

The desktop app and the terminal client share one data directory by default, and only one
client can open it at a time.

To fix this, do one of the following:

- Quit the other client. In the desktop app, click **Retry**.
- Use a different data directory, which is a different identity. In the terminal, start
  with `--data-dir <path>`. In the desktop app, click **Use a different data dir…** or set
  `RAINSHADOW_DATA_DIR`.

## A link is from an older or newer rainshadow

**Message:** "this link is from an older rainshadow" or "this link is from a newer
rainshadow"

The link was made by a client with a different protocol version than yours.

- If the link is from a newer rainshadow, update your client.
- If it's from an older rainshadow, ask the person who sent it to update and make a new
  link.

A data directory written by a newer client gives a similar message. Update the client.

## The server speaks a different protocol

**Message:** "this server speaks an older rainshadow API … ask its owner to update it", or
a message that names which side to update.

Your client and the server don't speak the same version of the server API. Your client
treats the server as offline and keeps your messages queued until one side is updated.
Update your client, or ask the server's owner to update the server.

## A server address is refused as plain HTTP

**Message:** "… is plain HTTP; rainshadow only talks to other machines over HTTPS. Ask the
server's owner for an https link"

Clients connect to servers on other machines only over HTTPS. Plain HTTP is allowed only
for a server on the same machine. Ask the server's owner for a link with an `https`
address. If the server moved to HTTPS, you can move your networks to the new address with
`/server move <old url> <new url>`.

**Caution:** The environment variable `RAINSHADOW_ALLOW_INSECURE_HTTP=1` turns this check
off. Use it only for a demo on your own local network. Anyone on the network path can then
see which mailboxes you use and when.

## A join is stuck waiting

When you join a network, the inviter's app admits you automatically, but only while it's
running. If your join keeps waiting, ask the inviter to open rainshadow. Their app must
also have been able to reach the server.

- To see your pending joins, enter `/network pending`.
- To stop waiting, enter `/network cancel <id>`, or click **Cancel request** in the
  desktop app.
- Invite links expire after 7 days. If yours expired, ask for a new one.

If the inviter's app admitted you but then quit or lost the server before it sent you the
network's state, your join stays unfinished. Ask for a new invite link. Your client replaces
the unfinished join with the new one and says "replaced an unfinished join with this
invite".

## An invite link stops working with invite_taken

**Message:** a server error with status 409 and the text "invite_taken"

When your client makes an invite link, it registers a key for the link's mailbox on the
server. The server refused because another live key already holds that mailbox. Only the key
that registered first can replace it until it expires. Make a new link; it gets a fresh
mailbox. If this happens to a link you just made, its mailbox ID leaked to someone who
registered first, or it's an extreme coincidence.

## A device link is refused because someone hasn't updated

**Message:** "not yet: … on this network uses a rainshadow that doesn't know about several
devices per person, and would drop off the network. Ask them to update first"

Linking a device is refused until everyone on the network runs a release that supports
several devices per person. Ask the people named in the message to update, then try again.
Their clients announce support the next time they run.

## A device link has expired

Device links work once and expire after 30 minutes. Make a new one with `/device link` on
the existing device, and keep its app open until the new device is in.

## The new device waits and nothing happens

The existing device lets the new one in only after you type the 6-digit code that the new
device shows. Enter it in the **Add another device** sheet, or run `/device confirm <code>`
on the existing device. If the code says it matches no device, check that the link came from
that device and hasn't expired.

## You can't read a channel after a long time offline

The server keeps messages for its retention period, 14 days by default. A device that
didn't run for longer than that misses those messages and can fall out of step with a
channel. See
[If you're offline longer than the retention period](Offline-and-message-delivery#if-youre-offline-longer-than-the-retention-period).

## Messages are stuck as queued or failed

Queued messages go out when the server is reachable again. Failed messages need you to
decide: enter `/retry` to send them again or `/discard` to drop them. See
[Offline and message delivery](Offline-and-message-delivery).

## The passcode is wrong

Check that Caps Lock is off and that you're opening the right data directory. On iOS and
Android, after three wrong passcodes each try waits longer, up to a minute.

If you forgot the passcode and can't unlock with Touch ID, Face ID, or a fingerprint, the
data on that device can't be recovered. If you have rainshadow on another device, remove
the locked device from your networks with `/device remove`, then start over on it and link
it again. See [Multiple devices](Multiple-devices). If it was your only device and you have a
recovery key, ask anyone on the network for a recovery link; see [Recovery key](Recovery-key).

## Touch ID isn't available in the desktop app

Touch ID unlock needs an app build signed by a registered Apple developer. Other builds
show why Touch ID isn't available. Use your passcode.

If Touch ID stopped working after you added or removed a fingerprint in macOS, set it up
again in Settings under **Encryption on this Mac**.

## macOS won't open the desktop app

The app isn't notarized, so macOS blocks it the first time. Open **System Settings** >
**Privacy & Security** and click **Open Anyway** next to the message about rainshadow.

If macOS still refuses, for example after you copied the app from another Mac, remove the
quarantine flag and sign it again for this Mac:

```sh
xattr -dr com.apple.quarantine /Applications/rainshadow.app
codesign --force --deep --sign - /Applications/rainshadow.app
```

## Notifications don't arrive on iOS

- Check that **Notifications** is on in the app's Settings and that iOS allows
  notifications for rainshadow.
- If the app says notifications aren't in this build, the build has no push relay.
- Senders' clients wake you only through push relays on their allowlist. If someone's
  terminal client or desktop app doesn't wake you, they may need to add the relay. See
  [Run a push relay](Run-a-push-relay).

## A relay URL is refused

**Message:** "bad relay URL: …"

A push relay URL must be `https://host[:port]`, with no path. Remove anything after the host
and port, such as a trailing `/v1`, and try again. The same rule applies to each URL in
`RAINSHADOW_PUSH_RELAYS` for the desktop app and the terminal client, but there a URL with a
path isn't refused: wake-ups to it are silently never sent.

## Related pages

- [Getting started](Getting-started)
- [Glossary](Glossary)
