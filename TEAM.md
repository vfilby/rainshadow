# rainshadow POC: team plan and ownership

Phase 1 (architect) is done: `SPEC.md`, the workspace, `rainshadow-proto` (complete) and
the stub signatures in `rainshadow-core`. Phase 2 runs three builders **in parallel in the
same worktree**, so ownership boundaries are strict.

> **Note (phase 4, protocol v1):** the server no longer has a one-commit-per-mailbox rule.
> A mailbox keeps up to 16 commits and clients apply the first *valid* one (SPEC §6.2,
> §8.4). The phase 2 briefs below describe v0.

## Ownership

| Builder | Owns (may edit) | Must not edit |
|---|---|---|
| **server** | `crates/rainshadow-server/**` | everything else |
| **core** | `crates/rainshadow-core/**` | everything else |
| **tui** | `crates/rainshadow-tui/**`, `assets/**` | everything else |
| architect / coordinator | `crates/rainshadow-proto/**`, root `Cargo.toml`, `rust-toolchain.toml`, `SPEC.md`, `TEAM.md`, `README.md` | – |

Rules:
1. **`rainshadow-proto` is frozen.** If you need a change, work around it locally and list the
   request in your final report as "proto change requests". Don't edit it.
2. **Dependencies:** add them to *your own* crate's `Cargo.toml` with explicit versions. Don't
   edit the root `[workspace.dependencies]` (you may *use* the entries already there via
   `x.workspace = true`). `Cargo.lock` is shared and cargo will update it; that's expected.
3. **The `rainshadow-core` public API (`src/api.rs`, `src/transport.rs`) is the contract with the
   TUI.** The core builder implements the bodies and may **add** methods, fields or variants.
   Renaming, removing or changing a signature must be listed in the final report. The TUI
   builder codes against the signatures as they are now.
4. **Don't commit.** The coordinator commits after each phase.
5. Build and test only your own crate (`cargo build -p <crate>`, `cargo test -p <crate>`).
   Other crates may be broken mid-flight; that's not your problem. Before finishing, also
   run `cargo build --workspace` and report (not fix) any failures elsewhere.
6. Never weaken §0 of SPEC.md: no plaintext names or IDs to the server, X-Wing
   ciphersuite, PURE_CIPHERTEXT wire policy, outer seal on everything stored.

## How the pieces connect

```
rainshadow (tui) ──calls──▶ rainshadow-core::Client ──Transport trait──▶ HttpTransport ──HTTP──▶ rainshadow-server
                                   │                         └─▶ MemTransport (tests)
                                   └── uses rainshadow-proto (kdf, seal, wire, app, invite, names)
rainshadow-server ── uses rainshadow-proto::api (+ ids, seal::MAX_SEALED_LEN)
```

* **Core ↔ server:** only through `rainshadow_core::transport::Transport`. Core tests use
  `MemTransport`, which must copy the server semantics exactly (seq from 1, one commit
  per mailbox → `CommitConflict`, slot overwrite, KP claim removes). Several `Client`s
  share one `Arc<MemTransport>` via `ClientConfig::transport_factory`. HTTP end-to-end
  tests against the real server belong to phase 3 (integration).
* **TUI ↔ core:** only through `rainshadow_core::api`. Core bodies are `todo!()` until the core
  builder finishes, so the TUI builder should define a small `Backend` trait inside the TUI
  crate, implement it for `rainshadow_core::Client`, and also implement a `FakeBackend` (canned
  networks, channels, messages and events) to develop and test the UI on its own. `--fake` runs it.

## Builder briefs

### server (`rainshadow-server`)
* axum 0.8, tokio, rusqlite (`bundled`), clap. Implement SPEC §6 exactly, using the types in
  `rainshadow_proto::api`.
* The commit CAS must be atomic (SQLite transaction or a unique partial index on
  `(mailbox) WHERE commit`).
* TTL sweeper; the seq counter survives as long as SPEC §6.4 requires.
* `--listen`, `--db`, `--ttl-secs`, `--write-token` (else generate, persist in the DB, and print once).
* Also expose `pub fn router(state) -> axum::Router` from a `lib.rs` so phase 3 can run the
  server in-process for tests.
* Tests: every endpoint, 409 race (concurrent commits → exactly one winner), auth, limits,
  TTL expiry (inject the clock), unknown-ID behaviour.

### core (`rainshadow-core`)
* Implement `HttpTransport`, `MemTransport`, the custom provider (libcrux crypto + persisted
  MemoryStorage) and everything in `api.rs` per SPEC §3–§9.
* Suggested private modules: `provider.rs`, `store.rs` (state.json / history), `group.rs`
  (MLS group wrapper: epoch keys, commit procedure §8.4), `network.rs` (directory, nicks, ops),
  `engine.rs` (poll loop, event emission).
* Tests with `MemTransport` and 3 clients:
  * create network → invite → join;
  * nick exchange;
  * open channel create/join by external commit;
  * `+i` channel invite;
  * query;
  * messages, replies, edits and reactions;
  * part;
  * concurrent commits resolve (both clients commit at once → both converge);
  * restart (drop the Client, reopen from data_dir, keep chatting).
* **Metadata test:** walk every byte stored in MemTransport and assert no nick, channel name,
  network name or member ID appears.

### tui (`rainshadow-tui`, binary `rainshadow`)
* ratatui + crossterm with the `event-stream` feature, tokio, clap.
* Weechat layout and command set per SPEC §10. IRC look: timestamps, `nick │ text`, `*` for
  actions, `-->`/`<--` join/part notices, `@` ops in the nicklist, unread counts in the buffer list.
* An ASCII mountain banner on startup, and the mountain app icon in `assets/` (SVG + note on generating
  `.icns` later).
* Pure functions for command parsing and line formatting, with unit tests. Render tests using
  ratatui's `TestBackend` against `FakeBackend`.
