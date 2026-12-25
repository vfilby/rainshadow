# Glossary

This page defines the terms used in rainshadow's documentation and apps. It's for anyone
who meets an unfamiliar word in the user manual or the security pages.

### bot

A member run by a program instead of a person, through the bot gateway `rainshadow-bot`.
Members see it marked as a bot. Whoever runs the gateway can read every channel the bot is
in. See [Bots](Bots).

### buffer

A window in a client: the status buffer, a network, a channel, or a direct message. The
terminal client and the desktop app number buffers for quick switching.

### channel

A named conversation inside a network, such as `#general`. Each channel is its own
encrypted group. A channel is open, invite-only, or secret. See
[Channels and direct messages](Channels-and-direct-messages).

### creation link

A single-use `rainshadow://…/create` link that lets you create one network on a server.
The server's owner makes it. It expires after 30 days.

### data directory

The folder where a client keeps your keys, networks, history, and files. Each data
directory is one identity. The desktop app and the terminal client share
`~/Library/Application Support/rainshadow` by default.

### device

One installation of a rainshadow client acting as you on a network. Each device has its
own keys. See [Multiple devices](Multiple-devices).

### device link

A single-use `rainshadow://…/device` link that adds another of your devices to a
network. It expires after 30 minutes.

### direct message

A private conversation between two network members, in its own encrypted group. Also called
a query, from IRC.

### epoch

One period in the life of an encrypted group. The group's keys change at every new
epoch, for example when someone joins or leaves. Developer mode shows epochs.

### fingerprint

A short summary of a device's or a member's public keys, shown as groups of hexadecimal
characters. Compare fingerprints to check who you're talking to. See
[Verify identities](Verify-identities).

### invite link

A single-use `rainshadow://…/join` link that lets one person join a network. An op makes
it. It expires after 7 days.

### invite-only channel

A listed channel that only its members can add people to. Everyone on the network can
see its name and topic.

### mailbox

A place on the server where clients leave and pick up sealed messages. Mailboxes have
random-looking 32-byte IDs that change over time, so the server can't tell what they
belong to.

### member ID

A random ID for you on one network. Your devices share it. It isn't shown in the apps
except in developer mode and `/whois`, and nothing links it to your member IDs on other
networks.

### network

A private community with its own members, nicks, ops, and channels, hosted on one
server. See [Networks](Networks).

### nick

Your name on one network. You can have different nicks on different networks.

### op

Short for operator. A network member who can invite people, remove members from the
network, and grant or remove op status. Ops show with `@` before their nick.

### open channel

A channel listed in the network's directory that anyone on the network can join.

### post-quantum

Resistant to attacks by a quantum computer. rainshadow's key agreement is post-quantum: it
combines X25519 with ML-KEM-768 so that recorded traffic can't be decrypted later. Its
signatures aren't yet. See [Post-quantum](Post-quantum).

### push relay

A small service, `rainshadow-push`, that wakes iPhones for notifications. It isn't part
of the rainshadow server and never sees messages. See [Notifications](Notifications).

### query

See direct message.

### retention period

How long the server keeps messages and files before it deletes them. 14 days by
default.

### secret channel

A channel that isn't listed and whose name and existence are hidden from everyone
outside it. Shown with a tag, like `#offshore~n7edv4`.

### server

A `rainshadow-server` that stores sealed messages for networks. It has no accounts and
can't read messages. See [Run a server](Run-a-server).

### tag

The characters after `~` in a secret channel's name, such as `n7edv4` in
`#offshore~n7edv4`. Every member sees the same tag. It tells apart secret channels with
the same name.

### X-Wing

The hybrid key encapsulation used inside MLS and for notifications: X25519 and ML-KEM-768
combined, so an attacker has to break both. See [Post-quantum](Post-quantum).
