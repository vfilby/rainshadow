# Networks

This page explains how to create and run a rainshadow network: inviting people, managing
ops, removing members, and leaving. It's for everyone on a network, and especially for ops.

A network is a private community, like an IRC network or a Slack workspace. It has its own
members, nicks, ops, and channels. Nothing links your identity on one network to your
identity on another, even when both use the same server.

## Create a network

To create a network, you need a creation link from the owner of a rainshadow server. See
[Create a network](Getting-started#create-a-network) in Getting started.

In the terminal client, the command is:

```
/network create [<creation link>] <name> [nick]
```

If you leave out the link, the client reads it from the clipboard. You become the
network's first op.

## Invite someone

Only ops can invite people to a network. An invite link works once and expires after 7
days. Your app must be running when the invited person uses the link, because it admits
them automatically.

### Desktop app

1. In the sidebar, open the network's menu and click **Invite someone to jpod…**, or
   choose **File** > **Invite** (<kbd>Command</kbd>+<kbd>I</kbd>).
2. Under **Who is it for?**, enter a note, for example `granny`. The note stays on your Mac.
3. Click **Create invite link**.
4. Click **Copy** and send the link to the person.
5. Under **Read them your fingerprint**, read your fingerprint to them over a channel you
   trust, such as a phone call or in person.

The copied link is hidden from clipboard managers and cleared from the clipboard after two
minutes.

### iOS and Android apps

1. In the network's actions menu, tap **Invite someone**.
2. Show the QR code to the person, or copy or share the link.
3. Read your fingerprint to them.

### Terminal client

Enter `/network invite`, optionally followed by a note:

```
/network invite for granny
```

The client copies the link to the clipboard and prints your fingerprint in groups of four.

### When they join

The moment your app admits the person, it shows you their fingerprint next to yours, so
you can compare them out loud right then. Both fingerprints also stay in the network's
chat as a notice, so you can scroll back to them later.

Until the person's first message arrives, their nick isn't known yet and they appear as
the first eight characters of their member ID, such as `037c6a2a`. Marking them by that
name works, and the mark stays when their nick arrives.

1. Ask the person to read you their fingerprint. It should match **Theirs** in the notice.
2. Read them yours. It should match what their join screen shows.
3. Mark that you compared:
   - Desktop: in the invite dialog, click **We compared, it matches**. If you closed the
     dialog, enter `/whois <nick>` and click **We compared, it matches** there.
   - Terminal: enter `/verify <nick>`, as the notice suggests.
   - iOS and Android: open the network's details, then **People**, then the member, and
     tap **We compared it: it matches**.

If the fingerprints don't match, don't mark them. Remove the member with
`/network kick <nick>` and send a new invite another way. For more, see
[Verify identities](Verify-identities#check-the-person-you-invited).

### Why the fingerprint matters

Anyone who sees an invite link can try to answer it. The joining app accepts the network
only if it comes from the op whose fingerprint is in the link, so a stolen link can't lead
someone into a fake network. Reading your fingerprint aloud lets the person check that the
link came from you. For more on fingerprints, see [Verify identities](Verify-identities).

## List and revoke invites

To see the invite links you made, do one of the following:

- Desktop: in the invite sheet, click **See all invites**.
- Terminal: enter `/network invites`.

To stop an unused link from working, click **Revoke** next to it, or enter
`/network revoke <id>`.

## Join a network

To join a network, you need an invite link. See
[Join a network](Getting-started#join-a-network) in Getting started.

While you wait for the inviter's app to admit you, your request is pending. To see
pending joins, enter `/network pending`. To stop waiting, enter `/network cancel <id>`, or
click **Cancel request** on the desktop.

## Change your nick

Your nick is your name on one network. To change it, enter `/nick <nick>`, for example
`/nick tahlequah`.

If two members choose the same nick, the one who chose it first keeps it. Others see the
later member as `nick~abcd`, where `abcd` comes from that member's ID.

## Set your picture

Your picture is shown beside your nick in the desktop app, iOS, and Android. Until you set
one, apps show an orca on a coloured disc; the colour comes from your member ID, so it
stays the same on every app.

- Desktop: open **Settings**, or click your own nick, and choose **Change picture…**.
- iOS: open **Settings**, and in **Picture** tap **Change picture**.
- Android: open **Settings**, and in **Your picture** tap **Change picture**.
- To go back to the orca, choose **Remove picture** in the same place.
- In the terminal client, enter `/avatar <path>`, for example `/avatar ~/Pictures/me.jpg`.
  To remove it, enter `/avatar clear`.

You have one picture for all your networks and devices: setting it on one device sets it on
the others. Apps take a PNG, JPEG, GIF, or WebP (phones also take their camera formats),
crop it to the centre square, and shrink it to 256 × 256 pixels before sending it.

Like your nick, your picture is something you say about yourself: anyone can pick any
picture. To check that someone is who they say, compare fingerprints. See
[Verify identities](Verify-identities).

## Manage ops

Ops can invite people, remove members from the network, and grant or remove op status. The
creator of a network is its first op. Ops show with `@` before their nick.

- To make someone an op, enter `/op <nick>`.
- To remove someone's op status, enter `/deop <nick>`. The last op can't be de-opped; make
  someone else an op first.

Only current ops can run these commands.

## Remove someone from the network

To remove a member from the whole network, enter the following command. Only ops can do
this.

```
/network kick <nick> [reason]
```

The member is removed from every channel and direct message on the network. The network's
keys change, so the removed member can't read anything new or write to the server for the
network. They keep what they already saw. To remove someone from only one channel, use
`/kick`. See [Channels and direct messages](Channels-and-direct-messages).

You can't kick yourself. To leave, use `/network leave`.

## Leave a network

When you leave a network, you leave it on all your devices. You're removed from every
channel and direct message in it, and its history is deleted from your devices.

- Desktop: in the network's menu, click **Leave network…** and confirm.
- iOS and Android: in the network's details, tap **Leave jpod** (your network's name), then confirm.
- Terminal: enter `/network leave`, then enter it again within 30 seconds to confirm.

To take only one device off the network, use `/device remove` instead. See
[Multiple devices](Multiple-devices).

## List your networks and servers

- To list the networks you're on, enter `/network list`.
- To list the servers your networks use, enter `/server list`.

You don't add servers by hand. A server is added when you use a creation link or invite
link that names it.

## Move a network to a new server address

If a server gets a new address, for example because its owner moved it behind HTTPS, your
networks can follow it:

```
/server move <old url> <new url>
```

Before it moves anything, the client checks that the new address is the same rainshadow
server and that it knows each network's key. The check sends a hash of the key, not the
key, so a mistyped or wrong address learns nothing it can use.

A server running a release from before this check can't answer it. The client then refuses
to move and says so. If you are sure the new address is your server, add `--force` to send
the keys the old way:

```
/server move <old url> <new url> --force
```

## Related pages

- [Channels and direct messages](Channels-and-direct-messages)
- [Verify identities](Verify-identities)
- [Command reference](Command-reference)
