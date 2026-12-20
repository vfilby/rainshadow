# rainshadow desktop: GUI spec (phase G)

The desktop app is a second client next to the TUI, not a replacement. Both are
first-class, both run on `rainshadow-core`, and both parse input with `rainshadow-commands`.
Anything a user can do in one should be doable in the other. Any new capability is designed in core
first, then exposed in both clients (TEAM-GUI.md).

> **Phase R (redesign) supersedes §3 Layout, §6 Visual design and the keyboard parts of §5.** The
> current layout, look, keys and trust surfaces are specified in
> [`docs/design/REDESIGN.md`](docs/design/REDESIGN.md) (built per `TEAM-REDESIGN.md`; core gaps
> C14–C21 in its §11). Highlights: no padlock or presence dot, numbered buffers under network bands,
> a For you list and Catch-up (⌘0), Letter/Log layouts (⌘⇧D), ⌥↑ selects a line in both clients,
> the Who can read panel (⌘⇧L), Details and What the server sees sheets. The rest of this file still
> applies.

## 1. Stack

| Layer | Choice | Notes |
|---|---|---|
| Shell | Tauri 2.13 (`tauri-build` 2.8), macOS 13+ | real `.app`, WKWebView, signed later |
| Backend | `apps/rainshadow-desktop/src-tauri` (`rainshadow-desktop` crate, lib `rainshadow_desktop_lib`) | runs `rainshadow_core::Client` in-process |
| Frontend | Svelte 5 + Vite 8 + TypeScript 5.9, pnpm | `apps/rainshadow-desktop/src` |
| Types | ts-rs 12 → `src/lib/api/bindings.ts` (generated) | `UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings` |
| Plugins | `tauri-plugin-notification` 2.8, `tauri-plugin-clipboard-manager` 2.5 | no shell/fs/http plugins |
| Tests | vitest (unit), Playwright against `pnpm dev` + MockBackend (e2e UI), `cargo test` (bridge) | |
| Toolchain | rustc pinned to **1.92.0** (tauri 2.13 needs ≥ 1.92; openmls ≥ 1.91) | `@tauri-apps/cli` from npm: `pnpm tauri …` |

Why not a browser web app: whoever serves the JS can swap it and read keys, which breaks
the untrusted-server model. In Tauri the UI is bundled and signed with the app, and keys stay
in Rust.

## 2. Principles

1. **Keys never touch JS.** The webview gets display DTOs only (`dto.rs`): no secrets,
   key material, epoch state, mailbox IDs or write keys. A creation link goes *in*
   (`create_network`) and never comes back out. Dev mode (SPEC §10.1) is the one exception
   to "no IDs": it shows epochs, mailbox IDs and a short ID of the write key's hash, never a
   secret.
2. **IRC-flavored, Mac-friendly.** IRC vocabulary and density (nicks, `#channels`,
   queries, `/commands`, compact lines), with Mac affordances on top (dialogs, menus, ⌘
   shortcuts, notifications, drag-select-copy that works).
3. **The command line is always available.** Every action has a dialog or button *and* a
   slash command in the composer, parsed by the same `rainshadow-commands` as the TUI.
4. **Render from events.** The UI re-queries on `buffer_opened/closed`, `members_changed`,
   `directory_changed`, `resync`, and otherwise applies `line` / `line_updated` / `topic`
   events incrementally. Same model as the TUI.
5. **Honest security UI.** Fingerprints shown as grouped hex wherever identity matters
   (whois, invite dialog, join confirmation). No "encrypted 🔒" theatre: everything is
   E2EE, so the UI marks the exceptions (pending, failed, unverified) instead.

## 3. Layout

```
┌──────────────┬──────────────────────────────────────────────┬────────────┐
│ ● ● ●  🏔    │ #general  — Salish Sea · be kind to the pod  │  5 members │  ← title/topic bar
├──────────────┼──────────────────────────────────────────────┼────────────┤
│ jpod       @ │ 21:03  blackberry  has anyone seen a stale…  │ @tahlequah │
│   #general 3 │        ↳ 2 replies                           │ @blackberry│
│   #songs     │ 21:04  * scarlet breaches approvingly        │  ruffles   │
│ 🔒#offshore      │ 21:05  blackberry  tahlequah: can you look…  ◀mention  scarlet │
│   blackbe… 2 │ 21:06  --> granny joined #general            │  granny    │
│ lpod         │                         [↩ reply][☺][✎][#id] │            │  ← hover actions
│   #watch     │                                              │            │
│              ├──────────────────────────────────────────────┤            │
│ + network    │ [tahlequah] message #general — / for commands│            │  ← composer
└──────────────┴──────────────────────────────────────────────┴────────────┘
```

**Sidebar (left, ~200px, resizable).** Networks in creation order. Under each, two
sections: **Channels** (joined `#channels`, alphabetical) and **Direct messages** (queries, by
last activity), each with a `+` (new channel · new DM via the palette). The TUI's buffer list
shows the same split with a `direct messages` divider. Channels with a **group** (a shared
label a listed channel's creator or an op sets, `/group`) sit under small foldable group
headers after the ungrouped ones, groups A–Z ignoring case; a folded group still shows the
channel you're in and sums its badges on the header (folds are kept in the GUI settings,
`collapsed_groups`). The network row opens its network buffer (network status, joins, nick
changes). Markers:
- `@` after the network name if I'm an op;
- secret channels get the lock icon in place of `#` (it means "not listed, only members know
  it exists", not "more encrypted"; no trailing word) and, like everywhere, their tag:
  `🔒offshore~n7edv4` (SPEC §8.2a; the TUI draws `◘` in place of `#`);
- invite-only channels (listed, but `/join` is refused; members `/invite`) get a faint `✉︎`
  after the name, also in the title bar (the TUI writes `(invite)`);
- unread count badge (dim), mention count badge (accent `--mention`), bold title if unread.

Hovering a network shows `+` (new channel) and `⋯` (invite, nick, list channels, leave).
`+ network` at the bottom opens Create/Join. The status buffer is reachable from the window menu
and ⌘0, not from the sidebar. It holds global notices and errors.

**Message pane (center).** One line per message, IRC density, monospace optional
(setting; default proportional UI font with a monospace timestamp/nick column):
- `HH:MM  nick  text`. The nick color is stable per nick (same hash as the TUI's nick colors)
  and right-aligned in a fixed-width column. The column's width (`nick_width`, 6..=24
  characters) is set by dragging the grip in the gap after it, not from Settings: it follows
  the pointer in whole characters, saves on release, double-click resets, ← → from the keyboard.
- Message text is **markdown**, rendered the same in both clients (`rainshadow_commands::markdown`;
  the app's `src/lib/markdown.ts` is a port checked against Rust-generated fixtures):
  `**bold**`, `*italic*`/`_italic_`, `~~strike~~`, `` `code` ``, fenced code blocks, `> ` quotes,
  `-`/`1.` lists, `#`–`###` headings, `[text](https://…)` and bare links. Line-oriented (every
  line stays a line); `_` only on word boundaries. Links are never fetched; a label that
  differs from its URL shows the URL after it. A click (or `o` on a selected line without a
  file) opens the link in the browser through the bridge (`open_link`, http(s) only, never
  the webview). Notices, reply quotes, search
  snippets and notifications show plain text. Topics render inline markdown.
- `/me` → `* nick text` in italics; notices (`-->`, `<--`, `--`) dimmed, full-width.
- Replies: a one-line `↳ parent-nick: snippet` quote above the text (click → scroll to parent).
- Thread roots: `↳ N replies` link → opens the thread panel.
- `(edited)` suffix; reaction chips under the line (`🌊 2`), click to toggle mine.
- Mentions of my nick: line gets a left accent bar and `--mention` tint.
- Hover actions (right edge): Reply (opens thread panel focused on composer), React
  (small picker: 👍 🌊 😂 👀 ❤️ + a field that finds any emoji by name), Edit (own lines
  only, inline edit),
  Copy msgid (6-hex prefix shown on hover; full id copied).
- Day separators; "new messages" divider at the first unread line when opening a buffer.
- Scrollback: loads the last 200 via `history`; "load older" once core supports paging
  (gap C6).
- Links are plain text in G2 (no auto-fetch, no previews: fetching leaks metadata). Clickable
  `http(s)` links open in the default browser only after a confirmation (later).

**Right panel.** Nicklist by default: ops first (`@nick`), then others, alphabetically,
with my own nick bold. Click a nick to open a popover with whois (fingerprint, op, "Open query",
op/deop and "Remove from network…" (`/network kick`, with a confirmation and reason) if I'm
op). In dev mode each nick has its short fingerprint (8 hex) after it. The panel switches to the **thread panel** when a thread is open: root on
top, replies below, its own composer (replies go to the root). Esc closes the thread and
the nicklist comes back. Collapsible (⌘⇧L). The sidebar and the thread panel resize by
dragging the line between them and the conversation (widths kept in the GUI settings,
`sidebar_width` / `thread_width`; double-click resets).

**Title bar.** Buffer title, topic (click to edit if permitted → `set_topic`), member
count, and for channels a ⚙ that opens Channel settings (§4). Network buffers show the
network name plus my nick and fingerprint. In dev mode a `dev` button opens the Dev panel (§4).

**Composer (bottom).** Single line that grows to multi-line with ⇧↩; ↩ sends.
- Prompt shows `[nick]` like the TUI.
- Starts with `/` → autocomplete popup of commands from `command_help` (name + usage);
  Tab completes nicks (from `names`) anywhere and `#channels` after `#`.
- `:na` → the same popup lists emoji by short name (`lib/emoji.ts`, generated from the
  Unicode names plus the GitHub/Slack shortcodes); ⇥ or ↩ inserts, Esc keeps typing. A
  finished `:joy:` becomes 😂 as the closing colon is typed.
- On ↩: `parse_command(input)` (the shared Rust parser), then the frontend dispatches the
  `Command` to bridge calls, the same way the TUI's `App::submit` does. Usage errors show inline under
  the composer, not as chat lines.
- ↑ in an empty composer edits my last message (IRC-client convention); ↑/↓ otherwise walk
  input history.
- Paste of a `rainshadow://` link into a channel composer → inline hint "This is an invite
  link. Join network?" with a button (never sends it to the channel by accident).

## 4. Dialogs and flows

All dialogs are in-window sheets (not OS windows). Each one names the equivalent slash command in
its footer ("or type `/network join <link> <nick>`").

1. **First run** (no servers): a full-window welcome with the mountain mark, then two choices:
   *Create a network* / *Join with an invite link*. Both start from a link, which names the
   server (there is no "add server"): Create takes a creation link, Join an invite link + nick.
2. **Dev panel** (dev mode: Settings → Developer mode or `/dev on`; `/dev` or the title bar's
   `dev` button opens it): for the current network, from `dev_info`: **Network** (local and
   server network IDs, server, generation, epoch, write key ID + registered, my member ID and
   fingerprint, **Check key** → `dev_check_key`: valid / expires in), **This buffer** (the open
   channel or query: kind, group ID, epoch, members, mailbox inner → stored + cursor, previous
   mailbox, join slot), **Mailboxes** (network, Welcome inbox and the previous one, KP store,
   open invites) and **Members** (nick, member ID, fingerprint, op/me). Monospace values,
   click to copy. Display only; never secrets.
3. **Create network**: a **creation link** from the server's owner (they mint single-use
   ones with `rainshadow-server ticket`; the sheet says so), name, nick. A used or expired
   ticket shows "ask the server's owner for a new one" inline. `/network create <name>`
   without a link opens this sheet prefilled.
4. **Invite** (ops): calls `create_invite`, shows
   - a big **Copy invite link** button (clipboard plugin; works over SSH too since the app
     is local),
   - the link in a selectable, wrapped monospace read-only field,
   - my fingerprint (grouped) with "they should see this fingerprint when joining",
   - "single-use · keep rainshadow open until they're admitted",
   - QR code: later (nice-to-have).
   **Device link** (`/device link`; SPEC §3.2): the command makes the link and opens a sheet
   with it as a **QR code** (always black on white; `src/lib/qr.ts`) for a phone to scan in
   Join a network, a **Copy device link** button for a computer, this device's fingerprint,
   and my devices by name (made-up ones like `amber-heron` until named) with Rename for this one. Nothing is copied or printed unasked.
   The sheet watches `devices`: when a new one appears it says "<name> is in" and the code
   leaves the screen; after 30 minutes it offers a new link instead. Then it follows the
   `history_transfer` events (`history_transfers` to start; one upload per network the link
   replicates to, SPEC §8.10): the Done button reads "Sending history…" until all are done,
   and closing the sheet (Done, Esc, X, backdrop; Esc from outside the sheet goes through
   `AppState.requestClose`, which asks the dialog's `closeGuard`) asks first while one is
   still going out. Quitting does too: ⌘Q is our own menu item (`MenuAction::Quit`) and the
   window's close button is intercepted with `onCloseRequested`; both go through
   `AppState.requestQuit`, which opens the `quit` dialog or calls `quit`.
5. **Join network**: one paste field (tolerant: whitespace and box-drawing characters are stripped by
   `clean_link` in the bridge), nick field. On submit, the dialog shows a waiting state with the inviter
   fingerprint from the link and keeps waiting in the background until `network_joined`.
   Duplicate joins show the core's "you're already on X" error inline.
6. **New channel**: name (auto `#`), then **Open** (listed in the directory, anyone on the
   network can join; the default) or **Secret** 🔒 (not listed, its name hidden from everyone
   outside it; members add people with /invite), then create. The footer shows the command
   (`/join #name` / `/join #name secret`). Open: if an open channel with that name exists →
   offer "Join it instead". Secret: always a new channel (it gets its own tag); if I'm already
   in secret ones of that name the dialog says so and offers "Open it" too.
7. **Channel directory** (`/list`): a sheet listing open channels with topic, member
   count and group, plus Join buttons, and the secret channels I'm in (🔒 in place of `#`,
   "secret", shown with their tags; only I see them). Invite-only channels I'm not in say "invite-only"
   instead of Join (core refuses the join; the ⌘K palette leaves them out too).
8. **Invite to channel**: nick picker (network members not in the channel).
12. **Channel settings** (title bar ⚙): name, **Open** / **Invite-only** and a free-text
   group with suggestions from the network's other groups. Editable when `list_channels`
   says `can_manage` (I'm in it and created it or I'm an op); otherwise read-only with "Only
   the channel's creator or a network op can change these". Secret channels can't be changed
   yet (the sheet says so). Save runs `set_channel_group`, `set_channel_invite_only`, then
   `rename_channel` (a rename keeps the buffer, only its title changes); the footer shows the slash forms
   (`/rename #new`, `/mode invite|open`, `/group <name>`, `/ungroup`; `/mode` and `/group`
   alone print the current state).
9. **Settings** (⌘,): theme (system/light/dark), message font (system/serif/monospace/a
   custom family), message size (px, Letter reads 1.5 px larger), text size (whole-window
   webview zoom in percent; ⌘= / ⌘- and View › Zoom step it),
   show msgids always, notifications (mentions+queries / all / none), developer mode, poll interval
   (restart required until core supports changing it live), data directory (read-only
   display + "Reveal in Finder"), **Encryption** (SPEC §9.1: encrypt with a passcode, change
   it, "Unlock with Touch ID", decrypt; password fields with `new-password` /
   `current-password` autocomplete), About (version, core version, licence).
11. **Unlock** (encrypted data dir): a full-window screen before anything else; the core
   isn't opened (no polling) until it's unlocked. A real `<form>` with a hidden username
   ("rainshadow (<data dir>)") and a `current-password` field, so password managers offer to
   fill and save it; "Unlock with Touch ID" when it's set up and the build supports it.
   Wrong passcode → inline error, field cleared. No recovery; the screen says so.
10. **Errors**: background `error` events → a dismissible banner in the affected buffer
   (or the status buffer); command errors → inline at the source (dialog field or composer).

## 5. Native integration (macOS first, then Windows and Linux)

The shell builds for macOS, Windows and Linux from one tree. macOS-only pieces stay behind
`cfg(target_os = "macos")` and degrade elsewhere: Touch ID → passcode only (`keychain.rs`
reports "not available on this platform"), the concealed pasteboard → on Linux arboard with
the `x-kde-passwordManagerHint` secret marker, on Windows the clipboard plugin (no
concealment from clipboard history), both with the same two-minute clear, the dock badge →
nothing (Tauri has no Windows/Linux equivalent), the app menu → its items move into File and
Help. Opening and revealing files and the release page go through `tauri-plugin-opener`.
`app_info.os` tells the webview where it runs; `src/lib/platform.ts` turns that into
shortcut spelling (`⌘⇧L` / `Ctrl+Shift+L`), wording ("this Mac" / "this computer", Finder /
Explorer / Files) and a `mac` / `windows` / `linux` class on `<html>` that gates the
overlay title bar inset. Windows installers (NSIS + MSI) and the Linux AppImage and .deb
(built on Ubuntu 22.04), all unsigned, come from `desktop.yml`. On Linux the menu is a GTK
menubar without Minimize/Maximize (muda's GTK 3 can't), a notification click is reported by
the notification server and opens its buffer (`native::on_notification_action`), and
`run()` sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` unless set, against blank WebKitGTK windows.
The items below describe macOS.

- **Notifications** (tauri-plugin-notification): on `line` events that mention me or
  arrive in a query, when the window is unfocused or another buffer is current. Title
  `nick in #chan` (`#chan~tag` for a secret channel) / `nick (query)`, body = text (setting to hide body). Click → focus the window,
  switch buffer. Mention detection moves to core (gap C3) so the TUI's highlight and the
  GUI's notifications agree.
- **Dock badge**: total mentions + query unreads (not all unreads, IRC channels are noisy).
  Set via `app.set_badge_count` / `set_badge_label` from the Rust side on unread changes.
- **Menu bar**: rainshadow (About, Settings ⌘,, Quit), File (New network ⌘N, Join network ⌘J,
  Invite ⌘I, New channel ⌘T), Edit (standard), View (Toggle nicklist ⌘⇧L, Show msgids,
  Theme, Zoom In ⌘= / Zoom Out ⌘- / Actual Size), Window (Status ⌘0, Command palette ⌘K).
- **Keyboard**: ⌘K command palette (TUI: Ctrl-K at the end of the input, or Ctrl-G): one fuzzy
  list of buffers, people (→ open a DM), directory channels (→ join), slash commands from the
  shared catalog (`rainshadow_commands::palette`; no-argument ones run, others fill the
  composer) and app actions (dialogs). `/` narrows to commands, `#` to channels, `@` to people
  and DMs; nothing typed lists mentions, then unread, then the rest. ⌘1..9 buffer
  N in sidebar order, ⌘[ / ⌘] previous/next buffer, ⌥↑/⌥↓ next unread, Esc closes thread or
  dialog, ⌘F find in buffer (client-side over loaded lines until core search, gap C7).
- **Single instance**: a second launch focuses the existing window. The TUI and the
  desktop app must not open the same data dir at once (gap C10).
- **Touch ID unlock** (`keychain.rs`, SPEC §9.1): a random wrapping key in the
  data-protection Keychain behind `BiometryCurrentSet`; core keeps the data key wrapped under
  it in `vault.json` next to the passcode wrapping. Needs a signed build with a keychain access
  group (app README); elsewhere Settings shows why it's unavailable and the passcode works as
  always. Only the unsigned path has been tested.

## 6. Visual design

- Palette from the icon (`assets/rainshadow.svg`): night sky `#232b4d → #0c1022`, moon
  `#ece6d3`, mountain ink `#07080c`, cloud `#c9cfe6`, rain `#8d97c4`. Tokens in `src/app.css`: dark is the
  default; light uses moon-paper backgrounds with ink text. "System" follows macOS.
- Accent: muted periwinkle (`--accent`). Mentions: warm amber (`--mention`). Nick colors: 12
  hues tuned for both themes, picked by the same hash as the TUI.
- Typography: SF Pro for UI, SF Mono for timestamps, msgids and optionally messages. 13px base.
- The mountain mark appears in: the app icon, the first-run screen, the empty
  status buffer, and the About box. No artwork clutter in the chat itself.
- Translucent sidebar (vibrancy) is optional and nice-to-have.

## 7. Bridge contract

Source of truth: `src-tauri/src/bridge.rs` (commands), `src-tauri/src/dto.rs` (types),
generated `src/lib/api/bindings.ts`, and `src/lib/api/backend.ts` (the `Backend` interface).

- **Commands** mirror `rainshadow_core::Client` 1:1 (snake_case in Rust, camelCase args in JS):
  `app_info, parse_command, command_help, poll_now, servers, networks,
  create_network, create_invite, join_network, kick_from_network, set_nick, set_op, list_channels,
  create_channel, join_channel, invite, part, set_topic, rename_channel,
  set_channel_invite_only, set_channel_group, open_query, send, send_action,
  edit, react, buffers, mark_read, names, whois, history, thread, resolve_msgid,
  dev_info, dev_check_key`.
- **Events**: one channel, `rainshadow://event`, payload `EventDto` (tagged by `type`),
  mirroring `rainshadow_core::Event`, plus `resync` when the forwarder lagged.
  `buffer_renamed { from, to }`: a channel got a new name. A channel is its group, so
  `from == to.id` and the UI just retitles the view (it could also move a view to another id:
  lines, paging, members, thread panel, selection, any dialog about it).
- **IDs**: network = 32 hex (local handle), member = base64url, msgid = 64 hex. Buffers
  are `BufferRef` (tagged by `kind`; a channel by its group ID, 32 hex, never its name: typed
  `#chan` / `#chan~tag` goes through `resolve_channel`); `bufferKey()` gives a stable string.
- **Errors**: `ErrorDto { kind, message }` with stable kinds (`no_such_channel`,
  `not_permitted`, `invalid`, `usage`, `empty`, `transport`, …).
- **Backends**: `TauriBackend` (invoke/listen) and `MockBackend` (canned world, bots);
  `createBackend()` picks Tauri when `__TAURI_INTERNALS__` exists, unless `?mock`.
  `?empty` starts the mock with no servers (first-run flow).
- **Config** until settings exist: `RAINSHADOW_DATA_DIR`, `RAINSHADOW_POLL_MS` env vars.
  Default data dir is shared with the TUI (same identity).

Contract changes (new command, DTO field, event) go through the bridge owner and require:
bridge.rs + dto.rs + regenerated bindings + `Backend` + `TauriBackend` + `MockBackend`.

## 8. Core gaps (for the core-usability builder)

Each item is designed in `rainshadow-core` (and `rainshadow-commands` if it has a slash form), then
used by **both** clients. M = must-have for phase G2, N = nice-to-have.

| # | Gap | Why | Both clients |
|---|---|---|---|
| C1 | **M · Don't hold the engine lock across network I/O.** `join_network`, `create_network`, `join_channel`, `invite`, `open_query`, `send` hold the engine mutex while doing HTTP, which stalls the poller and every query. Either release the lock around transport calls, or return early and finish via events. | GUI issues many concurrent calls; a slow server freezes the whole app (the TUI freezes its input loop too) | both |
| C2 | **M · Buffer activity metadata.** `BufferInfo` gains `mentions: usize` and `last_activity_ms: u64`, plus `Event::BufferUpdated(BufferInfo)` when unread/mentions/topic/title change. | sidebar badges, dock badge, query ordering without polling `buffers()` | both |
| C3 | **M · Mention detection in core.** `ChatLine.mentions_me: bool` (word-boundary match on my current nick in that network, case-insensitive; queries count as direct). | one definition for TUI highlights and GUI notifications | both (TUI drops its own matcher) |
| C4 | **M · Leave a network.** `leave_network(network)` (self-remove proposal + local cleanup) and `/network leave`. | today a test network can't be removed | both |
| C5 | **M · Data-dir lock.** `Client::open` takes an exclusive lock file; a second open fails with a clear error ("already open by another rainshadow client (pid N)"). | TUI and desktop default to the same data dir; concurrent writers corrupt state | both |
| C6 | **M · History paging.** `history_before(buffer, before: Option<MsgId or ts>, limit)`. | scrollback beyond the last N lines | both (TUI PgUp at top loads more) |
| C7 | N · Local search. `search(query, buffer: Option<BufferId>, limit)` over history files. | ⌘F / `/search` | both |
| C8 | N · Kick. `kick(channel, nick, reason)` (ops / channel creator; uses the existing removal policy), `/kick`. | moderation | both |
| C9 | N · Pending joins and invites. `pending_joins()` (with inviter fingerprint, age) + `cancel_join`; `invites(network)` (outstanding/used) + `revoke_invite`. | GUI shows "waiting for inviter…" and lets you cancel | both |
| C10 | N · `Event::NetworkUpdated(NetworkInfo)` on nick/op/member-count/name changes. | avoids re-querying `networks()` on every `members_changed` | both |
| C11 | N · Connectivity. `Event::ServerStatus { url, reachable, last_ok_ms }` from the poller. | offline indicator | both |
| C12 | N · `mark_unread(buffer, from: MsgId)`. | "mark unread from here" | both |
| C13 | N · Live poll interval. `set_poll_interval(Duration)`. | settings without restart | both |

Not core: theme, fonts, notification preferences, window state. These are per-client
settings stored by each client (the GUI uses its own settings file in the app config
dir; the TUI keeps flags).

## 9. Testing

- `cargo test -p rainshadow-desktop`: DTO round-trips, the event tag format, and bindings freshness.
- `pnpm test`: vitest for pure frontend logic (mock semantics, formatting, command
  dispatch, nick colors).
- `pnpm e2e`: Playwright drives `pnpm dev` (MockBackend) through first run, send/reply/thread,
  react/edit, dialogs, keyboard shortcuts. No server or crypto needed.
- Real-app smoke (integration phase): `rainshadow-server` + the built `.app` with a temp
  `RAINSHADOW_DATA_DIR`, plus a TUI client in the same network; check that messages flow both ways.

## 10. Status (phase G3)

Done and verified against the real `.app` (debug build, stdin driver, see the app README)
with a real `rainshadow-server` and a real `rainshadow` TUI as the other user: first-run create
network (with the server explainer), invite dialog + Copy, TUI joins with the link, nick
shown on join, channel create + topic, messages both ways, reply/thread panel, reaction,
edit, query, search, history trim-on-leave + paging back to the start, kick with
confirmation + reason (authenticated "removed by" notice on both sides), leave network,
data-dir lock in both directions (TUI refuses; app shows the locked screen, Retry works).

Only against the mock (Playwright): ⌘K / ⌘1..9 / menu events, theme switching, notification
detail setting, the nick column grip, "use a different data dir", channel creator kick (the real
path is covered by core tests).

Not verified on screen: native notifications and the dock badge (decisions are unit-tested;
the debug log shows calls succeed), clipboard clearing after 2 minutes (unit-tested on a
private pasteboard).

Known gaps: local state is plaintext (0600 files) unless encrypted at rest (SPEC §9.1,
optional). Phase R closed the others: leaves are seams in the log (C16), unread and mention
counts survive restarts (C14, `local.json`), and the top bar has labelled buttons.

## 11. Offline handling (polish phase)

- Core keeps a persistent outbox of plaintext intents (say, /me, reply, edit, react, topic),
  encrypted at send time; lines carry `state: sent | pending | failed` and change via
  `line_updated`. `connectivity` events (and `connectivity()` at startup) drive the offline
  banner; commands that need the server fail fast with error kind `offline`.
- Failed sends: **Retry** calls `retry_pending(id)` (same message id and place, pending
  again) then `retry_now`; **Discard** calls `discard_pending(id)`, and core removes the line
  for good (`line_removed`, plus `line_updated` for the parent's reply count).
- Verified against the real `.app` (debug stdin driver) with a TUI peer: banner on outage,
  queued send shown pending, friendly offline error, banner gone and line sent after the
  server returns, peer receives it.

## 12. Encryption at rest (SPEC §9.1)

- `app_info.locked` → the unlock screen; the core isn't opened until `unlock(passcode)` /
  `unlock_touch_id()` succeeds (error kind `wrong_passcode` otherwise). Settings →
  Encryption: `encryption_status`, `enable_encryption`, `change_passcode`,
  `disable_encryption`, `set_touch_id`. Passcodes go in once and never come back out; the
  bridge zeroizes its copies (the webview's strings can't be).
- Verified against the real `.app` (debug build, stdin driver) with a real server: encrypt
  from Settings (files become ciphertext, history file names change, a scan of the data dir
  finds no names, message text or token), restart → unlock screen with no connection to the
  server, wrong passcode → inline error, right passcode → the secret channel and its history
  are back; change passcode in Settings (the TUI then accepts only the new one). Touch ID:
  only the unsigned path (Settings shows why it's unavailable); the signed path is untested.

## 13. Shared files (SPEC §8.8)

- **Sending:** 📎 in the composer (channels and queries), dropping files anywhere on the window
  (an overlay says where they go), or pasting an image (named `Pasted image HH.MM.SS.png`).
  Files are staged as removable chips; ↩ uploads them in order, the typed text going with the
  first as its caption, with "Encrypting and uploading name (n of m)…" while it runs. Too-large
  files (> 64 MB) are refused when staged. `/attach` opens the picker.
- **No paths cross the bridge.** The webview reads the `File` and sends its bytes as the raw
  body of `send_file` (metadata in the percent-encoded `x-rainshadow-file` header), so JS still
  has no way to make the app read a file. Tauri's native file drop is off
  (`dragDropEnabled: false`) so drops arrive as DOM events.
- **Receiving:** images the core sniffs as PNG/JPEG/GIF/WebP (≤ 16 MB) show inline from a blob
  URL (CSP `img-src` allows `blob:`), fetched when the line scrolls into view; click for full
  size, Esc closes. Everything else is a card: name, size, **Save** (to Downloads, never
  overwriting, quarantine-flagged) and then **Show in Finder** (`reveal_file`, only for paths
  `save_file` returned this session). Nothing is opened or run from the app. `/save <msgid>`
  saves too.
- Bridge: `send_file`, `file_preview` (raw bytes; error kind `not_image`), `save_file`,
  `reveal_file`; `ChatLineDto.file` (`FileDto`: name, mime, size, cached, previewable).
  The mock implements all of them; e2e covers pick → caption → inline image → save → reveal,
  and drop.
