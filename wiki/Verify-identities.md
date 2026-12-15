# Verify identities

This page explains fingerprints and how to check that the people you talk to are who they
say they are. It's for everyone using rainshadow, and especially for ops who invite people.

## Why verify

rainshadow encrypts everything end to end, but encryption only helps if you're talking to
the right person. Nicks are chosen freely, so a nick alone proves nothing. Each member has
keys, and a fingerprint is a short summary of those keys. If your fingerprint for someone
matches the fingerprint their own device shows, you're talking to them and not to someone
in between.

Compare fingerprints over a channel you already trust: in person, on a phone or video call
where you recognize the voice, or through another app you trust. Don't compare them in
rainshadow itself.

## Fingerprints

A fingerprint is shown as groups of hexadecimal characters, such as
`3f9c 2a1b 0e44 …`.

- **Device fingerprint.** Each device has its own signing key on each network, and its own
  fingerprint.
- **Identity fingerprint.** A member's identity fingerprint covers all their devices on
  that network. With one device, it's that device's fingerprint. It changes when they add
  or remove a device.

Fingerprints are per network. The same person has different fingerprints on different
networks, so nothing links their identities across networks.

## Check the inviter when you join

When you join a network, the invite link contains the inviter's fingerprint. Your client
accepts the network only if it comes from that key, so a stolen invite link can't lead you
into a fake network.

You still need to check that the link came from the person you think:

1. Before you join, ask the inviter to read their fingerprint to you over a channel you
   trust.
2. Compare it with **Your inviter's fingerprint** on the join screen.
3. After you join, the app shows the fingerprint again. Compare it and click
   **It matches**.

If it doesn't match, click **It doesn't…**, leave the network, and tell the inviter
another way.

The inviter's side is in [Invite someone](Networks#invite-someone).

## Check the person you invited

Anyone holding your invite link can answer it, so the inviter checks the joiner too. When
your app admits someone on your invite, it shows their fingerprint next to yours, in the
network's chat and wherever you're looking at the time:

- Desktop: the invite dialog moves to **They're admitted** and shows both fingerprints
  with **We compared, it matches**.
- Terminal: the current buffer and the network buffer get the two fingerprints and the
  `/verify <nick>` command to run once they match.
- iOS and Android: a toast says who joined and shows their fingerprint; the network's
  chat keeps both.

Until their first message, the joiner's nick isn't known and they appear as the first
eight characters of their member ID. You can mark them by that name; the mark follows the
member, not the name.

Compare over a channel you already trust and mark it as described under
[Mark that you compared](#mark-that-you-compared). If it doesn't match, remove the member
and invite again another way.

## See someone's fingerprint

- Terminal and desktop: enter `/whois <nick>`. The output includes their member ID,
  fingerprint, and op status.
- Anyone admitted on your invite: scroll back in the network's chat to the notice that
  starts "compare fingerprints with".
- Desktop: click a nick in the title bar or the member list to open their card.
- iOS and Android: open the member's details.

To see your own fingerprint on the phone apps, look for **Your fingerprint** in the
network's details.

## Mark that you compared

After you compare a member's fingerprint with them, mark it. The mark is kept only on your
device; nobody is told.

| To | Desktop | iOS and Android | Terminal |
|---|---|---|---|
| Mark that it matches | On their card, click **Compare**, then **They match** | **We compared it: it matches** | `/verify <nick>` |
| Remove the mark | On their card, click **Unmark** | **Forget that we compared** | `/unverify <nick>` |

Members you compared show a check mark in member lists.

If a compared member's fingerprint changes, for example because they added or removed a
device, the mark resets and the client tells you clearly. Compare again before you trust
the new fingerprint. A change can be harmless, such as a new phone, but you should hear
about it from them.

## Watch for device changes

Everyone on a network sees a notice when a member adds or removes a device, with the
device's fingerprint. If someone adds a device you don't expect, ask them about it. See
[Multiple devices](Multiple-devices).

## Related pages

- [Networks](Networks)
- [Multiple devices](Multiple-devices)
- [Security deep dive](Security-deep-dive)
