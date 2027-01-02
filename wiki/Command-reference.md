# Command reference

This page lists every slash command in rainshadow. It's a reference for users of all
clients. The terminal client and the desktop app parse commands the same way; the iOS and
Android apps accept them in the composer too.

In the syntax, `<value>` is required, `[value]` is optional, and `a|b` means one of the
listed words. `<msgid>` is 4 or more characters of a message ID. `#channel` can be a secret
channel's `#name~tag`, with 6 or more characters of the tag. Unless a row says otherwise,
any member can run the command.

To see help for one command in the client, enter `/help <command>`.

## Getting started

| Command | Description |
|---|---|
| `/network create [<creation link>] <name> [nick]` | Create a network with a creation link from a server owner. Without a link, the client reads it from the clipboard. You become the first op. |
| `/network invite [note]` | Ops only. Make a single-use invite link, valid for 7 days, and copy it to the clipboard. The note stays on your device. |
| `/network join [<invite link>] <nick>` | Join a network. Without a link, the client reads it from the clipboard. |

## Channels and direct messages

| Command | Description |
|---|---|
| `/join #channel` | Join an open channel, or create it if it isn't in the directory. For a secret channel you're in, `/join #name~tag` switches to it. Alias: `/j`. |
| `/join #channel secret` | Create a new secret channel. `+s` works in place of `secret`. |
| `/list` | Show the channel directory and the secret channels you're in. |
| `/invite <nick> [#channel]` | Add a network member to a channel you're in. |
| `/query <nick>` | Open a direct message. Alias: `/q`. |
| `/msg <nick\|#channel> <text>` | Send one message without switching to the conversation. |
| `/part [reason]` | Leave the current channel, on all your devices. Alias: `/leave`. |
| `/close` | Close the current direct message on this device. Alias: `/wc`. |
| `/topic [text]` | Show or set the channel topic. |
| `/rename #new-name` | Creator or op. Rename a listed channel. |
| `/mode [invite\|open]` | Show or set who can join a listed channel. Setting it needs the creator or an op. |
| `/group [name]` | Creator or op. File a listed channel under a sidebar group that everyone sees. |
| `/ungroup` | Creator or op. Take a listed channel out of its group. |
| `/move up\|down` | Move the current channel, or in a network buffer the network, in your own sidebar. |
| `/section [name]` | Put the current channel in a section of your own sidebar; without a name, back to the top. Only you see it. |
| `/section up\|down` | Move the current channel's section in your sidebar. |
| `/section rename <name>` | Rename the current channel's section. Renaming it to another section's name merges the two. |
| `/layout reset` | Go back to the shared groups in this network, on all your devices. |
| `/names` | Show the member list. |
| `/whois <nick>` | Show a member's member ID, fingerprint, devices, and op status. |

## Messages and threads

| Command | Description |
|---|---|
| `/me <text>` | Send an action line. |
| `/reply <msgid> <text>` | Reply in a message's thread. Alias: `/r`. |
| `/thread <msgid>` | Open a thread in the thread panel. |
| `/edit <msgid> <text>` | Edit your own message. |
| `/react <msgid> <emoji>` | Add or remove a reaction. |
| `/attach <path> [caption]` | Share a file of up to 64 MB. Alias: `/upload`. |
| `/save [msgid] [path]` | Save a shared file. The default folder is `~/Downloads`; existing files are never overwritten. Without a message ID, the selected file or the newest one here. |
| `/open [msgid]` | Save a shared file and open it with your default app. Only documents, pictures, audio, and video. |
| `/search <text>` | Search your local history in all conversations. Alias: `/find`. |
| `/search -here <text>` | Search only the current conversation. |
| `/unread <msgid>` | Mark the conversation unread from this message. |
| `/retry [msgid]` | Send failed messages again, and check offline servers now. |
| `/discard [all\|<msgid>]` | Drop failed messages for good. With `all`, also drop queued messages. |
| `/why <msgid>` | Show who a message was sealed for and where and how long the server holds it. |

## What needs you

| Command | Description |
|---|---|
| `/catchup` | Show everything new, and what's for you, by network. |
| `/done [network]` | Mark everything read on that network, including followed threads. |
| `/next` | Go to the next thing that needs you. |
| `/back` | Go back to the buffer you came from. |
| `/follow [msgid]` | Follow a thread, so its new replies are for you. |
| `/unfollow [msgid]` | Stop following a thread. |
| `/notify [all\|you\|quiet]` | Show or set how loud the current conversation is. |
| `/notify block <nick>` | On a phone with push notifications, stop that person's devices from waking yours through the current conversation. They aren't told. `/notify unblock <nick>` undoes it. |
| `/hook add <name>` | Make a webhook that posts into the current channel, and show its link. Give the link to `rainshadow-hook` (see [Webhooks](Webhooks)). The channel's creator or a network op, in a listed channel; any member, in a secret one. |
| `/hook list` | The channel's webhooks: name, who made it, how often its key was rotated. |
| `/hook link <name>` | Show a webhook's link again. Only on the device that made it. |
| `/hook remove <name>` | Revoke a webhook: its link stops working and the channel is told. |
| `/highlight [list]` | List your highlight words on this network. Alias: `/hl`. |
| `/highlight add <word>` | Add a word that counts as a mention of you. |
| `/highlight del <word>` | Remove a highlight word. |

## Who can read

| Command | Description |
|---|---|
| `/privacy [server\|network\|here]` | Show who sees what in this conversation, what the server sees, what others on the network learn, or what this device keeps. |
| `/verify <nick>` | Mark that you compared a member's fingerprint with them. The mark is kept only on your device. |
| `/unverify <nick>` | Remove that mark. |

## Moderation and membership

| Command | Description |
|---|---|
| `/op <nick>` | Ops only. Make a member an op. |
| `/deop <nick>` | Ops only. Remove a member's op status. The only op can't be de-opped: make someone else an op first. |
| `/kick <nick> [#channel] [reason]` | Ops, or the creator of a listed channel. Remove someone from a channel. Alias: `/k`. |
| `/network kick <nick> [reason]` | Ops only. Remove someone from the whole network, including every channel and direct message. |
| `/nick <nick>` | Change your nick on the current network. |
| `/avatar <path>` | Set your picture, shown beside your nick in the apps, on every network you're on. Takes a PNG, JPEG, GIF, or WebP file and shrinks it to a small square. `/avatar clear` goes back to the default orca. The terminal client doesn't show pictures. |
| `/network pending` | List joins that are waiting for an inviter. |
| `/network cancel <id>` | Stop waiting for a join. |
| `/network invites` | List invite links you made. |
| `/network revoke <id>` | Stop an unused invite link from working. |
| `/network leave [--key <recovery key>]` | Leave the current network on all your devices and delete its local history. In the terminal client, enter it twice within 30 seconds to confirm. With recovery gating on and other devices of yours on the network, the key is needed. |
| `/network recover [<link>] <nick> [--key <recovery key>]` | On a new device, take your identity back with a recovery link and your recovery key. Every other device you had on that network is removed. See [Recovery key](Recovery-key). |
| `/network list` | List the networks you're on. Alias: `/net` for `/network`. |
| `/server list` | List the servers your networks use, with each one's retention and the release it runs. |
| `/server move <old url> <new url> [--force]` | Point your networks at a server's new address, after checking that it's the same server. The check sends a hash of each network's key, never the key. `--force` lets it send the keys to a server too old to answer the hash. |

## Devices

| Command | Description |
|---|---|
| `/device link` | Make a single-use link, valid for 30 minutes, to add another of your devices to you. It joins this network first, then every other network you're on. The desktop and phone apps show it as a QR code. |
| `/device add [<device link>]` | On the new device, use a device link. Without a link, the client reads it from the clipboard. The new device then shows a 6-digit code to type on the existing device. |
| `/device confirm <code>` | On the existing device, let in the new device that shows this code. A device link adds nobody until you do. |
| `/device list` | List your devices on this network. Alias: `/devices`. |
| `/device name <name>` | Name this device, 1 to 40 characters. Only your devices see the name. |
| `/device remove <name or fingerprint> [--key <recovery key>]` | Remove one of your devices from every network you're on. A fingerprint needs 8 or more hexadecimal characters. With recovery gating on, the key is needed. |
| `/device history [days]` | Fetch older history from whichever of your other devices answers first, 30 days by default, up to 3650. |

## Recovery key

| Command | Description |
|---|---|
| `/recovery setup` | Make your recovery key and show it once. Write it down; it's stored nowhere. |
| `/recovery status` | Show whether recovery is set up and which networks it protects. Alias: `/recovery`. |
| `/recovery gating on\|off [--key <key>]` | Whether removing one of your devices asks for the key. Changing it where networks are bound needs the key. |
| `/recovery link <nick>` | Make a recovery link, valid for 7 days, for a member who lost every device. Any member can. |
| `/recovery rotate --key <old key>` | Replace the recovery key; shows the new one once. |
| `/recovery forget` | Drop the key held in memory since you typed it (it's kept 10 minutes). |
| `/recovery skip` | Stop suggesting a recovery key on this device when you create or join a network. |

## Client

| Command | Description |
|---|---|
| `/set [<key> <value>]` | Terminal only. Show or change settings. See [Terminal client](Terminal-client#settings). |
| `/dev [on\|off]` | Turn developer mode on or off. With no argument while it's on, print the network's IDs, mailboxes, and members. Never shows secrets. |
| `/buffer <n>` | Switch to buffer number `n`. Alias: `/b`. |
| `/ids` | Show or hide the message ID column. |
| `/poll` | Check the server for new messages now. |
| `/help [command]` | Show help. `/help start` shows the first steps. |
| `/quit` | Exit. Alias: `/exit`. |

## Related pages

- [Terminal client](Terminal-client)
- [Desktop app](Desktop-app)
- [Glossary](Glossary)
