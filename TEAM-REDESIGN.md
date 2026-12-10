# rainshadow phase R (redesign): team plan and ownership

Spec: [`docs/design/REDESIGN.md`](docs/design/REDESIGN.md) (decisions in §0 are settled). Background:
the six proposals in `docs/design/proposals/` and their mockups. Same process as phase G2
(`TEAM-GUI.md`): **six builders in parallel in one worktree**
(`/Users/vfilby/Projects/rainshadow/.claude/worktrees/redesign`), strict ownership, the coordinator commits.

## Ownership

| Builder | Owns (may edit) | Must not edit |
|---|---|---|
| **core** | `crates/rainshadow-core/**`, `crates/rainshadow-commands/**` | everything else |
| **bridge** | `apps/rainshadow-desktop/src-tauri/**` (contract changes per GUI.md §7: additive only) | everything else |
| **tui** | `crates/rainshadow-tui/**` | everything else |
| **fe-shell** | `src/app.css`, `src/App.svelte`, `src/main.ts`, `index.html`, `src/lib/state/**`, `src/lib/api/**` (not `bindings.ts`), `src/lib/palette*`, components `Sidebar`, `TopBar`, `NickList` (→ Who can read), `Mountains`, `OfflineBanner`, `Toasts`, `dialogs/QuickSwitcher`, new `Icon`, `CatchUp`, `Horizon`, `KeysSheet`, `NickCard`, `assets` for the sprite | conversation and flow components |
| **fe-conversation** | `MessageList`, `MessageLine`, `ThreadPanel`, `Composer`, `Markdown`, `FileCard`, `ReactionPicker`, new `CommandReceipt`, `AudienceLine`, `MessagePath`; `src/lib/format*`, `markdown*`, `dispatch*`, `files*`, `chantag*` | shell and flow components |
| **fe-flows** | `Dialog`, `Dialogs`, `dialogs/**` (not QuickSwitcher), `FirstRun`, `Unlock`, `StartupError`, `DevOffline`, `ErrorText`, new `Details`/`PrivacySheet` dialogs | shell and conversation components |
| coordinator | `GUI.md`, `SPEC.md`, `README.md`, `TEAM-*.md`, `docs/**`, root Cargo files, `crates/rainshadow-proto/**`, `-server/**`, `-e2e/**` | – |

`src/` = `apps/rainshadow-desktop/src`. Each frontend builder owns its own e2e spec files
(`e2e/shell.spec.ts`, `e2e/conversation.spec.ts`, `e2e/flows.spec.ts`); fix existing specs in
`e2e/app.spec.ts` etc. only where your change broke them, and say so.

## Rules

1. **Don't commit, stash, branch or checkout.** The coordinator commits after the phase.
2. **Shared files, additive only.** fe-conversation and fe-flows may make *additive* edits to
   `src/lib/state/**` and `src/lib/api/{backend,mock,tauri}.ts` (new fields, methods, events), never
   restructure. Re-read the file immediately before each edit (others are editing it too); keep edits
   small. List every shared-file addition in your report.
3. **Tokens and icons come first.** fe-shell lands `tokens.css` into `app.css` and `Icon.svelte` + the
   sprite in its first hour. Others style in component `<style>` blocks using the tokens; if you need a
   new token, add it in your component and list it (fe-shell promotes it).
4. **Bridge contract** (GUI.md §7): bridge adds commands, DTO fields and events for C14–C21 and
   regenerates `bindings.ts` (`UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings`). Frontend
   codes against `MockBackend` first and wires `TauriBackend` once the binding exists. No renames or
   removals.
5. **Core API:** additive. New `ChatLine`/`BufferInfo` fields break struct literals in the TUI fake
   backend and the bridge DTOs; list them, each owner fixes their crate. Local stores must open
   existing data dirs without loss.
6. **Every new core capability lands in both clients** (REDESIGN §11, §12). Slash forms go in
   `rainshadow-commands` with parser tests.
7. Never weaken SPEC.md §0 or GUI.md §2 (no secrets to JS, no network fetches from the webview, strict
   CSP). No presence, no read receipts, no server-side anything.
8. **Build and test only your part** (below). Before finishing, run `cargo build --workspace` (Rust
   builders) or `pnpm check` (frontend) and report, don't fix, failures elsewhere.
9. Look at your work: frontend builders screenshot their screens (Playwright against `pnpm dev` on
   your own port: shell 1541, conversation 1542, flows 1543; stop servers when done) in dark and
   light, compare with the proposal mockups, and iterate until it looks right.

## How each part is checked

| Part | Commands |
|---|---|
| core | `cargo test -p rainshadow-core -p rainshadow-commands`; `cargo clippy -p rainshadow-core -p rainshadow-commands --all-targets -- -D warnings` |
| bridge | `cargo test -p rainshadow-desktop`; clippy on it; bindings regenerated |
| tui | `cargo test -p rainshadow-tui`; clippy; `cargo run -p rainshadow-tui -- --fake` renders |
| frontend | `cd apps/rainshadow-desktop && pnpm check && pnpm test && pnpm build && pnpm e2e` |
| whole (coordinator) | all of the above + `cargo test --workspace` + `pnpm tauri build --debug --bundles app` |

## Report (each builder, when done)
What landed (by REDESIGN section), what didn't and why, shared-file and contract additions, test
results with counts, and screenshots (frontend) under `docs/design/build/<builder>/`.
