# Channels and direct messages

This page explains the kinds of channels, how to create, join, and manage them, and how to
send direct messages. It's for everyone on a rainshadow network.

Every channel and every direct message is its own end-to-end encrypted group. Only its
members can read it.

## Channel kinds

A channel is one of three kinds. You choose open or secret when you create it. A channel
that was created as open can later be switched between open and invite-only.

| | Open | Invite-only | Secret |
|---|---|---|---|
| Listed in the network's channel directory | Yes | Yes | No |
| Who can see the name and topic | Everyone on the network | Everyone on the network | Members only |
| How people get in | Anyone on the network can join | A member invites them | A member invites them |
| Shown as | `#general` | `#general` | `#offshore~n7edv4` |
| Can share a name with other channels | No, listed names are unique | No | Yes |
| Can be renamed or grouped | Yes, by its creator or an op | Yes, by its creator or an op | No |
| Who can remove members | Ops and the channel's creator | Ops and the channel's creator | Ops |

A secret channel is hidden from everyone outside it, including other network members,
former members, and the server. Use a secret channel when the existence of the
conversation is private, not only its content.

**Note:** A channel's kind is fixed. You can't list a secret channel later or make a listed
channel secret. Making a listed channel invite-only stops new self-joins but doesn't hide
anything the network already saw, such as its name.

**Note:** An invite-only channel is fully locked only when every member uses a current
version of rainshadow. If some members use an older version, `/mode invite` tells you
whose. Until they update, a channel action of theirs can let people join on their own
again. Someone on an older version can't be invited to a locked channel until they update.

## Secret channel tags

A secret channel always shows a tag after its name, like `#offshore~n7edv4`. The tag comes
from the channel's group, so every member sees the same tag. Several secret channels can
have the same name; the tag tells them apart.

To name a secret channel in a command, use `#name~tag`. You can type any 6 or more
characters of the tag. If you're only in one channel with that name, `#name` alone works.

If two of your secret channels have the same name and the same first characters of their
tags, your client shows a few more characters of each tag. This only changes what you see.

## Create a channel

To create an open channel, enter `/join #name` with a name that isn't in the directory yet:

```
/join #general
```

To create a secret channel, add `secret`:

```
/join #offshore secret
```

`/join #offshore +s` works too. Each `/join #name secret` makes a new secret channel, even
if you're already in one with that name.

On the desktop, you can also choose **File** > **New Channel** (<kbd>Command</kbd>+<kbd>T</kbd>),
enter a **Name**, choose **Open** or **Secret**, and click **Create channel**. On iOS and Android, tap
**New channel**.

## Join a channel

To see the channels you can join, enter `/list`, or click **Browse channels…** in the
desktop sidebar. The list shows listed channels with their mode and group, and the secret
channels you're in.

To join an open channel, enter `/join #name`. You can read messages sent from the moment
you join, but not earlier ones.

You can't join an invite-only or secret channel yourself. A member has to invite you.

## Invite someone to a channel

Any member of a channel can add another network member to it:

```
/invite <nick> [#channel]
```

If you leave out the channel, the current one is used. For example,
`/invite ruffles #offshore~n7edv4`. On the desktop, open the **⋯** menu in the title bar and click
**Add someone to #offshore…**.

The invited person can read messages from the moment they're added, not earlier ones.

## Leave a channel

To leave the current channel, enter `/part [reason]`. You leave it on all your devices.

## Set the topic

To show the topic, enter `/topic`. To set it, enter `/topic <text>`. Any member of the
channel can set the topic. A listed channel's topic is visible to everyone on the network.

## Manage a listed channel

The creator of a listed channel and the network's ops can change it while they're in it.
Everyone on the network sees the change.

| To | Enter |
|---|---|
| Rename the channel | `/rename #new-name` |
| Show who can join | `/mode` |
| Let only members add people | `/mode invite` |
| Let anyone on the network join | `/mode open` |
| File the channel under a sidebar group | `/group <name>` |
| Remove it from its group | `/ungroup` |

A renamed channel keeps its history, unread counts, and queued messages. Groups are
sections in the sidebar that every member sees, for example `projects`.

Secret channels can't be renamed. To use a different name, create a new secret channel.

## Remove someone from a channel

To remove a member from a channel, enter:

```
/kick <nick> [#channel] [reason]
```

Network ops can remove anyone. The creator of a listed channel can remove people from that
channel. To remove someone from the whole network, see
[Remove someone from the network](Networks#remove-someone-from-the-network).

## See who's in a channel

- To show the member list, enter `/names`. In the terminal, you can also press <kbd>F3</kbd>.
  On the desktop, press <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>L</kbd> to open **Who can read**.
- To see a member's details, including their fingerprint, enter `/whois <nick>`.

Ops show with `@` before their nick.

## Send direct messages

A direct message, also called a query, is a private conversation between two network
members. It's its own encrypted group, so nobody else on the network can read it or tell
that it exists.

- To open a direct message, enter `/query <nick>`, for example `/query blackberry`. On the
  desktop and mobile apps, you can also choose **Message someone**.
- To send one message without switching to the conversation, enter
  `/msg <nick> <text>`. `/msg #channel <text>` works for channels.
- To close a direct message, enter `/close`.

**Note:** Closing a direct message only closes it on the device where you close it.

## Related pages

- [Messages, threads, and files](Messages-threads-and-files)
- [Networks](Networks)
- [Command reference](Command-reference)
