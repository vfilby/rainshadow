# Security policy

rainshadow is end-to-end encrypted group chat. What the server and other members can and
can't learn, every fix so far, and what is still open are documented in the wiki:

- [Security deep dive](https://github.com/vfilby/rainshadow/wiki/Security-deep-dive): the
  design and its threat model.
- [Security updates](https://github.com/vfilby/rainshadow/wiki/Security-updates): every fix,
  with the release it shipped in and the test that pins it.
- [Known limitations](https://github.com/vfilby/rainshadow/wiki/Security-deep-dive#known-limitations):
  each open item is also a GitHub issue labelled `security` and `known-limitation`.

## Reporting a vulnerability

Report security problems privately through
[GitHub's private vulnerability reporting](https://github.com/vfilby/rainshadow/security/advisories/new),
not in a public issue. Include what you found, how to reproduce it, and the release or commit
you tested.

Expect an acknowledgement within a week. rainshadow is a prototype maintained by one person.
Fixes ship as releases from `main` (every push is a release) and are logged on the Security
updates page.

## Supported versions

Only the latest release is supported. Clients check for updates when they start.

## Scope

The Rust crates (client engine, server, push relay, protocol), the terminal, desktop, iOS
and Android apps, and the deployment files under `docker/`. The threat model is in
[SPEC.md](SPEC.md), sections 0, 13 and 14.
