# rookery

An end-to-end encrypted, metadata-minimizing chat system with IRC-style naming
(networks, `#channels`, queries, nicks, ops) and a weechat-style terminal client.
A rookery is a raven colony.

* **MLS** (OpenMLS) with the post-quantum hybrid **X-Wing** ciphersuite (X25519 + ML-KEM-768).
* **Dead-drop server:** clients post sealed blobs to rotating, derived 32-byte mailbox IDs
  and poll them. The server has no accounts, user IDs, group IDs or names.
* Self-hosted or central: the same `rookery-server` binary.

Status: proof of concept. See `SPEC.md` for the design and `TEAM.md` for the build plan.

## Layout

| Crate | What |
|---|---|
| `crates/rookery-proto` | wire formats, mailbox derivation, outer seal, invite links |
| `crates/rookery-server` | `rookery-server` relay (axum + SQLite) |
| `crates/rookery-core` | client engine (MLS, mailboxes, local state) |
| `crates/rookery-tui` | `rookery` terminal client |

## Build

```sh
cargo build --workspace     # toolchain 1.91.1 is pinned and installed automatically by rustup
cargo test --workspace
```
