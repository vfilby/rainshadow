# rainshadow documentation

rainshadow is an end-to-end encrypted chat system that keeps as little as possible visible to
the server. It uses IRC-style concepts: networks, `#channels`, direct messages, nicks, and ops.
You can use it from a terminal client, a desktop app for macOS, Windows, and Linux, an iOS app, or an Android app.

**Note:** rainshadow is a prototype. It hasn't had an external security audit.

<!-- downloads:start -->
## Download the apps

Download the macOS, Windows, Linux, and Android apps from the
[releases page](https://github.com/vfilby/rainshadow/releases). For other clients, see
[Getting started](Getting-started#install-a-client).
<!-- downloads:end -->

## Use rainshadow

- [Getting started](Getting-started): install a client and join or create your first network.
- [Networks](Networks): invite people, manage ops, and leave a network.
- [Channels and direct messages](Channels-and-direct-messages): open, invite-only, and secret
  channels.
- [Messages, threads, and files](Messages-threads-and-files): formatting, replies, reactions,
  file sharing, and catching up.
- [Offline and message delivery](Offline-and-message-delivery): what happens when the server is
  out of reach.
- [Multiple devices](Multiple-devices): use one identity on your computer and phone.
- [Recovery key](Recovery-key): take your identity back if a device is lost or stolen.
- [Notifications](Notifications): choose what wakes you and what it shows.
- [Webhooks](Webhooks): let CI, alerts, and scripts post into a channel.
- [Bots](Bots): run a member that a program drives, to read and answer in channels.
- [Protect your data](Protect-your-data): passcodes, Touch ID, and encryption on your device.
- [Verify identities](Verify-identities): make sure people are who they say they are.

### Clients

- [Desktop app](Desktop-app) for macOS, Windows, and Linux
- [Terminal client](Terminal-client)
- [iOS app](iOS-app)
- [Android app](Android-app)

### Reference

- [Command reference](Command-reference)
- [Glossary](Glossary)
- [Troubleshooting](Troubleshooting)

## Host rainshadow

- [Run a server](Run-a-server): host a relay for your group and let people create networks.
- [Run a push relay](Run-a-push-relay): send notifications to your own iOS app build.

## Security

- [Security deep dive](Security-deep-dive): the threat model, what each party can see, and known
  limitations.
- [Cryptography](Cryptography): algorithms, key derivation, and every encryption layer in detail.
- [Post-quantum](Post-quantum): what already resists a quantum computer, what doesn't yet, and
  what each step waits on.
- [Security updates](Security-updates): every security fix, the release it shipped in, and the
  tests that pin it.
- [Protocol specification](https://github.com/vfilby/rainshadow/blob/main/SPEC.md): the full
  protocol, for implementers.

## Contribute

- [Build from source](Build-from-source): build, test, and release rainshadow, and edit this
  documentation.
