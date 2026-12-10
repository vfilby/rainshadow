# rainshadow GUI phase G2: team plan and ownership

Phase G1 (architect) is done: `GUI.md`, the `rainshadow-commands` crate (shared slash-command
parser, TUI switched over), the Tauri 2 + Svelte 5 scaffold in `apps/rainshadow-desktop`, the
bridge contract (`bridge.rs`, `dto.rs`, generated `bindings.ts`, `Backend` interface with
`TauriBackend` and `MockBackend`), and the icon set. `cargo test --workspace`, clippy
`-D warnings`, `pnpm check`, `pnpm test`, `pnpm build` and `pnpm tauri build --debug
--bundles app` all pass.

Phase G2 runs **four builders in parallel in the same worktree**, with strict ownership.

## Ownership

| Builder | Owns (may edit) | Must not edit |
|---|---|---|
| **bridge/packaging** | `apps/rainshadow-desktop/src-tauri/**` except the *contract* (see rule 3) | everything else |
| **frontend** | `apps/rainshadow-desktop/src/**` (except generated `src/lib/api/bindings.ts`), `index.html`, `vite.config.ts`, `svelte.config.js`, `tsconfig.json`, `package.json`, `playwright.config.ts`, `e2e/**` | Rust anywhere |
| **core-usability** | `crates/rainshadow-core/**`, `crates/rainshadow-commands/**` | everything else |
| **tui-parity** | `crates/rainshadow-tui/**` | everything else |
| coordinator | root `Cargo.toml`, `rust-toolchain.toml`, `GUI.md`, `TEAM-GUI.md`, `README.md`, `SPEC.md`, `crates/rainshadow-proto/**`, `crates/rainshadow-server/**`, `crates/rainshadow-e2e/**` | – |

## Rules

1. **Don't commit.** The coordinator commits after the phase.
2. **Build and test only your own part** (commands below). Other parts may be broken
   mid-flight. Before finishing, run `cargo build --workspace` and report (don't fix)
   failures elsewhere.
3. **The bridge contract is frozen for this phase** except through the process in GUI.md §7:
   - *Contract* = command names/arguments/return types in `bridge.rs`, every type in
     `dto.rs`, `bindings.ts`, and the `Backend` interface in `src/lib/api/backend.ts`.
   - The **bridge** builder may *add* commands/DTO fields/events (for core gaps C1–C6 and
     the brief below). For each it updates `dto.rs` + `bridge.rs`, regenerates `bindings.ts`,
     and lists every addition in its report. No renames or removals.
   - The **frontend** builder codes against the current contract plus `MockBackend`. It may
     mirror additions in `Backend`/`MockBackend`/`TauriBackend` only once they appear in
     `bindings.ts`; otherwise it lists what it needs in its report.
4. **Core API**: the core builder may add methods, fields, variants and events. Renames,
   removals and signature changes must be reported. New `ChatLine`/`BufferInfo` fields
   break struct literals in other crates (TUI fake backend, bridge DTOs). List them; each
   owner fixes their own crate.
5. **Every new core capability lands in both clients.** Core adds it; tui-parity exposes
   it in the TUI; bridge + frontend expose it in the GUI. Slash forms go in
   `rainshadow-commands` (core builder) with tests.
6. Never weaken SPEC.md §0 or GUI.md §2 (no secrets to JS, no network fetches from the
   webview, CSP stays strict).

## Briefs

### bridge/packaging (`apps/rainshadow-desktop/src-tauri`)
- Notifications per GUI.md §5. "Mention or query" decided in one function (core's
  `mentions_me` once C3 lands; until then a word-boundary match on my nick). Suppress for
  the buffer the user is looking at: add `set_view_state { focused_buffer, window_focused }`.
- Dock badge (mentions + query unreads) driven by core events.
- Native menu bar per GUI.md §5, emitting `rainshadow://menu` events to the frontend.
- Single instance (second launch focuses the window).
- GUI-only settings (theme, font, notifications, show msgids) as JSON in the app config
  dir via `get_settings` / `set_settings`.
- Expose core gaps C1–C6 as core lands them.
- `pnpm tauri build --bundles app,dmg`; document signing/notarization (not performed) in
  `apps/rainshadow-desktop/README.md`.
- Tests: `cargo test -p rainshadow-desktop` (every event variant converts, settings round-trip,
  notification decision).

### frontend (`apps/rainshadow-desktop/src`)
- Replace the placeholder `App.svelte` with GUI.md §3–§6: sidebar, message pane, nicklist /
  thread panel, title/topic bar, composer with command dispatch (mirror `App::submit` in
  `crates/rainshadow-tui/src/app.rs`), the dialogs in §4, ⌘K quick switcher, shortcuts, themes,
  the mountain mark on first run.
- Port the TUI nick-color hash so colors match across clients.
- State in Svelte 5 runes modules (`src/lib/state/*.svelte.ts`): buffers, lines per
  buffer, members, current buffer, fed by `onEvent` + queries.
- Tests: vitest (stores, dispatch, formatting, nick hash); Playwright `e2e/` against
  `pnpm dev` + MockBackend: first run (`?empty`), create network, invite copy, send + bot
  threaded reply, react, edit, /join, quick switcher.

### core-usability (`crates/rainshadow-core`, `crates/rainshadow-commands`)
- Implement GUI.md §8 **C1–C6**; then C7–C13 in order if time remains.
- Slash forms: `/network leave`, `/kick` (C8), `/search` (C7), with parser tests.
- Tests (`MemTransport`): C1 a slow transport doesn't block `buffers()`/`history()`;
  mentions; leave network; data-dir lock (second open fails, released on shutdown/drop);
  paging. Keep the plaintext-metadata test passing.

### tui-parity (`crates/rainshadow-tui`)
- Adopt new core capabilities as they land: `/network leave`, highlights from
  `mentions_me` (drop the TUI matcher), PgUp at the top loads older history, a clean
  data-dir-lock error at startup, `/kick` and `/search` if added.
- TUI polish: separate mention counts in the buffer list, `/network invite` prints the
  inviter fingerprint, `/help` layout.
- Keep `--fake` working; `TestBackend` renders for new UI.

## How each part is checked

| Part | Commands |
|---|---|
| bridge | `cargo test -p rainshadow-desktop`; `cargo clippy -p rainshadow-desktop --all-targets -- -D warnings`; `UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings` after contract changes |
| frontend | `cd apps/rainshadow-desktop && pnpm check && pnpm test && pnpm build && pnpm e2e` |
| core | `cargo test -p rainshadow-core -p rainshadow-commands`; clippy on both |
| tui | `cargo test -p rainshadow-tui`; clippy |
| app bundle | `cd apps/rainshadow-desktop && pnpm tauri build --debug --bundles app` |
