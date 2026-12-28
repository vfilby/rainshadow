# Offline and message delivery

This page explains what happens to your messages when a server can't be reached, how to
resend or drop messages that failed, and how long the server keeps messages. It's for
everyone using rainshadow.

## How delivery works

rainshadow has no live connection to the server. Your client seals each message and leaves
it on the server. Other members' clients check the server every few seconds and pick it up.
The server holds messages for its retention period, 14 days by default, then deletes them.

Because of this, the people you write to don't need to be online when you send. They get
your message the next time their client runs, as long as that's within the retention
period.

## When the server is unreachable

Both clients keep working when a server is offline.

- You can keep writing. Messages, actions, replies, edits, reactions, and topic changes are
  queued. They show dimmed and marked as queued until they're sent.
- Queued messages go out in order when the server is back, even if you restart the client
  in between.
- Commands that need the server, such as creating, joining, inviting, kicking, or leaving,
  say that the server is offline instead of failing silently.

The desktop app marks the network in the sidebar and shows a banner if the outage lasts
more than two minutes. The banner names the server, says how many messages are waiting,
and clears itself when the server answers. The terminal client shows the same information
in its status bar.

Queued messages are stored in your data directory. They're encrypted there if your data
directory is encrypted. See [Protect your data](Protect-your-data).

## Retry or discard failed messages

A message fails when the server refuses it for good, for example because you were removed
from the channel in the meantime. Failed messages are marked as not sent, with the reason.

| To | Desktop and mobile | Terminal |
|---|---|---|
| Send a failed message again, in the same place | Click or tap **Retry** | `/retry [msgid]` |
| Check offline servers now instead of waiting | **Try now** in the offline banner | `/retry` |
| Drop a failed message | Click or tap **Discard** | `/discard <msgid>` |
| Drop all failed messages | | `/discard` |
| Drop all failed and queued messages | | `/discard all` |

**Caution:** Discarded messages are gone for good.

## Check the server now

Clients check for new messages every 2 seconds by default. To check right away, enter
`/poll`. On the desktop, you can change the interval under **Poll interval (ms)** in
Settings.

## If you're offline longer than the retention period

The server deletes messages after its retention period, 14 days by default. If a device
doesn't run for longer than that, it misses what was sent in the meantime. Its keys for a
channel can also fall behind the channel's current keys, and then it can't read new
messages there either.

To get back into an open channel, join it again. For an invite-only or secret channel, ask a member to invite you again.
There's no automatic recovery yet.

## See where a message went

To see who a message was sealed for and where and how long the server holds it, select the
message and press <kbd>i</kbd>, or enter `/why <msgid>`.

A message is sealed for the people in the channel when it's sent. Someone who joins later
can't read it, even though they're a member now. To see who those people were, select **Who
was that?**. The answer is one of the following:

- **A list of names.** Your device recorded the members when it sent or received the
  message.
- **Probably, followed by names.** Your device didn't record the members, so it works them
  out from today's members and the joins and leaves in its history since. This is an
  estimate, and it's wrong if that history is missing any. Messages from before this
  feature, and messages copied from your other devices, show an estimate.
- **It can't say.** The history on your device doesn't account for every join and leave
  since.

## Related pages

- [Messages, threads, and files](Messages-threads-and-files)
- [Troubleshooting](Troubleshooting)
