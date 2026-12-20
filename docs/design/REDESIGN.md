# The combined redesign (phase R)

The owner reviewed the six proposals in `docs/design/proposals/` and asked for all of them, combined,
with one exception: **no serif channel title**. This file is the single spec the builders work from.
Where it is silent, follow the named proposal's `PROPOSAL.md` and mockups. Where a proposal conflicts
with this file, this file wins.

Shorthand: `calm P1` = proposal calm, item P1. Core gaps continue GUI.md §8's numbering (C14+).

## 0. Decisions (settled, don't re-open)

| Question | Decision |
|---|---|
| Serif | **Never in working chrome** (no serif channel title, network names, day headings or thread root). `--font-display: ui-serif` only for "quiet moments": empty states, the start-of-history line, first-run / unlock / welcome headlines. |
| Default message layout | **Letter** (calm P1). **Log** (one IRC line per message) via ⌘⇧D or Settings, global with a per-buffer override. No Cozy for now. TUI is always Log-like. |
| Colour system | identity `tokens.css`: alpenglow = "you" (focus, primary, mentions, your unread line), rain = server weather (offline, queued, server notices), sage = ok/reachable, red rock = failed for good only. Contrast floor `--fg-muted` ≥ 4.5:1. Nick ramp: 12 OKLCH slots, same FNV-1a hash as the TUI. |
| Catch-up on launch | Open Catch-up on launch **only when something is "for you"**, else the last buffer. Setting to change. |
| Unread counts | Counts only for **for-you** items (DMs, mentions, replies to me, followed threads). Ordinary unread: bold name + dot. Quiet buffers: dim, no dot. |
| "What needs me" | GUI: nav's **For you** section at the top of the sidebar. TUI: keys' status-line hotlist with reasons. ⌥A / Alt-A jumps to the next item in both. No status line in the GUI. |
| ⌥↑ / ⌥↓ | **Select a line** in both clients (keys P3 = audit A4 fix). Next-activity moves to ⌥A. |
| ↑ in empty composer | Walks input history in both (TUI semantics). Edit last message: ⌥↑ then `e`. |
| ⌥ letters on non-US keyboards | Match shortcuts on `KeyboardEvent.code`. When the composer has text, ⌥+letter types (å) instead of triggering. ⌥+arrows always act. |
| Tab | Completes only when the caret follows a word character (nick) or a `/command` prefix; otherwise Tab moves focus. F6 cycles sidebar → messages → composer. |
| Right column | **Closed by default.** ⌘⇧L toggles trust's **Who can read** panel (replaces the nick list). Threads open in the same column at 468px (calm P6). |
| Above the composer | One slot: trust's **audience line** normally; keys' **command receipt** while the input starts with `/`. |
| Padlock | Only for secret channels, **in place of `#`** (see Channel kinds), then their faint mono tag (`offshore~n7edv4`); no trailing word. Invite-only: faint word *invite*. |
| Presence | Nothing that looks like presence. DMs: no glyph (nick colour) in the sidebar; "last spoke" from local history in the nick card. Green only for server reachability, written out. |
| Leaks | Admit them plainly (trust P6), versioned with SPEC §13. |
| Composer (owner feedback 2026-12-10) | A roomy rounded box with space around it. **No `nick@network` chip** (the sidebar band says who you are). **No standing hints** (placeholder says "/ for commands"; keys in ⌘/). The audience line shows **only when the audience changed** since you last wrote there; sending acknowledges it. Offline and transient hints still show under the box. |
| Channel kinds (owner 2026-12-10) | open / invite-only / secret; secret channels show a lock in place of #; `/join #chan secret` (+s; `closed`/+i still accepted) |
| Sidebar sections (owner feedback 2026-12-10) | Each network keeps **"channels" and "direct messages" headings** (lowercase labels, + on hover), with groups as dividers inside channels. Numbers continue across both. |
| Who can read: one place (owner feedback 2026-12-10) | The **Details sheet** is the only place. The title bar's kind pill ("open · 5 can read") opens it on Who sees what; ⌘⇧L, the roster's +N, the composer's "who?" and `/names` open it on Members, which now carries the member actions (compare, message, op, remove). **No right-column Who can read panel** and no ⓘ button: the title bar has a **settings icon** (tune) that opens the same sheet, on Settings for channels and on Who sees what for direct conversations (the ⋯ menu no longer repeats it). The right column is for threads only. |
| Deferred (not this phase) | keys P6 ⌘Z undo, keys P7 split panes, nav "open thread as buffer", calm Cozy density. Echo toasts ("same as typing `/group projects`") are in. |

## 1. Look (identity)

- **Tokens:** adopt `docs/design/proposals/identity/tokens.css` into `app.css` (keep variable names;
  `--fg-faint` becomes decoration only; information text uses `--fg-muted`). Check with
  `node docs/design/proposals/identity/contrast.cjs`. Light theme = sandstone paper.
- **Icons:** `icons.svg` → bundled sprite + `Icon.svelte`. Replace every emoji/Unicode UI glyph
  (TopBar, MessageLine, Sidebar, Composer, FileCard, NickList, ThreadPanel, OfflineBanner,
  ReactionPicker). Weather icons carry state: moon = servers answer, cloud = queued line, rain = server
  out of reach. Settings use `tune`, not a gear.
- **Type:** SF Pro 13/1.5 for everything in chrome (channel title 15–16/600 sans). Mono only for
  checkable things: times, tags, fingerprints, msgids, commands, server URLs, sizes (tabular numerals).
  Section labels lowercase. Serif only per §0.
- **Mark:** tile only where the app introduces itself (first run, unlock, About). In-app: the **ridge**
  line (`mark-ridge.svg`) as start-of-history ("The beginning of #general · open channel on jpod ·
  started by blackberry on 3 Dec") and empty states; the **horizon** at the sidebar foot (56px, collapses
  to a 32px icon footer when the sidebar is short) = connection indicator.
- **Shape and motion:** identity §6–7 (radii, `--rim`, elevations, `--ease-settle`, 110/180/280/700ms).
  One global `prefers-reduced-motion` block makes everything instant (audit A6), including smooth scrolls.

## 2. Layout

```
┌────────────────────┬─────────────────────────────────────────────────┬──────────────┐
│ ⌘K Jump to or run… │ jpod / #general  open · 5 can read  ⌕ Details ⋯ │ (closed by   │
│ for you            │ Salish Sea · be kind…  blackberry ruffles +3    │  default:    │
│  blackberry · dm 2 │─────────────────────────────────────────────────│  Who can read│
│  ↳ stale join slot │        (ridge) The beginning of #general         │  or Thread)  │
│ ─ jpod as tahlequah│  blackberry 18:43                               │              │
│ 1 # general      • │  has anyone seen a stale join slot…             │              │
│ 2 # offshore~n7edv4    │  ↳ 3 replies · ruffles, granny · last 18:51     │              │
│ 3 # shallows       │ ── 3 new since you stepped away at 18:20 ──     │              │
│   projects ────    │  …                                              │              │
│ 4 blackberry     2 │ Sealed for blackberry, ruffles, granny and you  │              │
│ ─ lpod as tahlequah│ [tahlequah@jpod] Write to #general              │              │
│ (horizon) clear ·2 │ ↩ send · ⇧↩ new line · / commands               │              │
└────────────────────┴─────────────────────────────────────────────────┴──────────────┘
```

### 2.1 Sidebar (nav P2, P3; keys P1; trust P10)
- **Jump** field (⌘K) at the top.
- **Catch-up** row (⌘0) with the for-you count; it is the GUI's buffer 0 and absorbs the status
  buffer's notices (nav P1).
- **For you** section: up to 4 rows (network colour tick, title, one-line reason, time); "+N more in
  Catch-up". Rows leave once seen. ⌥A walks it.
- **Network bands:** ridge glyph in the network's local colour (picked locally, never sent), name
  (sans, 14/600), right side "as tahlequah" + `@` if op, rain icon when that server is out of reach.
- **Buffers:** one flat list per network, numbered in dim mono (numbers = ⌘1–9 order, continuing
  across networks; ⌘K + `12↩` past 9). Channels `#name`, secret with a lock for `#` and faint
  tag, invite-only faint *invite*. DMs after channels, no heading, nick-coloured, no glyph.
  Groups are a faint inline divider ("projects ────"), foldable only when > 5 channels. Order
  stable; drag to reorder later (not now).
- Unread/count rules per §0. Mentions/for-you counts in alpenglow.
- **Foot:** horizon + "clear · 2 networks" / "rain over jpod · 1 waiting", `+ network`, settings.

### 2.2 Title bar (nav P5, P6; trust P4 pill; audit U3)
- `jpod / #general` (network dim, sans), topic below in `--fg-muted`.
- Kind pill: `open · 5 can read` / `secret · 4 can read` / `direct · blackberry`. Click → Who can read.
- Roster: up to 8 nicks in nick colours (ops first), else "ruffles, scarlet +6". Click a nick → **nick
  card**: fingerprint, compared state, last spoke (local), shared channels, Message / Mention /
  Compare; footer "From this Mac's history. rainshadow has no presence…".
- Labelled buttons: search (⌘F), **Details**, ⋯ (invite to channel, invite to network, new channel,
  notify level, Log/Letter for this buffer). No unlabelled glyph cluster.

### 2.3 Right column
- **Who can read** (trust P4): header sentence, members with "sees from" and compared state, blocks for
  Rest of network / Earlier members / The server, link to What the server sees.
- **Thread** (calm P6 + nav P4): 468px, root shown once larger (sans 15/500), replies in runs, horizon
  for new replies, "✓ following" toggle, composer "Reply to the thread" + hint "replies stay here ·
  #general sees the count".

## 3. Conversation (calm, trust, identity)

- **Letter** (calm P1): 66ch measure centred with a 64px time gutter; runs (same sender, < 5 min,
  no day break or event between) with one name + time; per-line time on hover/focus in the gutter.
  Webhook entries (`~name`) never form runs: each is its own event with its own name and time.
  Body 14.5/1.55.
- **Log** (calm P2): today's IRC line, with ghost timestamps, quiet colours, same dividers.
- **Weather line** (calm P5): adjacent joins/parts/nick/topic notices fold into one faint line, click
  expands. Membership changes in *channels* are **seams** instead (trust P2), never folded.
- **Seams** (trust P2, needs C16): `+ granny  blackberry added granny. 5 can read from here on.` with the
  consequence line; removals show "removing scarlet…" until the commit lands; secret channels open with
  an origin card (or "You joined here" for late joiners). Counts only when known exactly, else
  "earlier messages".
- **Unread line** (calm P3, identity colour): "3 new since you stepped away at 18:20" (needs C14 for
  the time; falls back to "3 new"); faint wash below, fades with `mark_read`. Never red.
- **Mentions** (calm P4): highlight the nick word in alpenglow + 2px margin hairline, plus sr-only
  "mentions you" (audit A8). No row flood.
- **Thread hints** as a sentence: "3 replies · ruffles, granny · last 18:51 · 1 new · following".
- **Line actions:** hover/focus toolbar with **words** (Reply · React · Edit · Mark unread · ⋯ with
  Copy id); keyboard select mode (keys P3): ⌥↑ selects newest, ↑↓ move, `r` reply in thread, `t` open
  thread, `+` react, `e` edit (own), `y` copy id, `u` mark unread, `i` why (message path), Esc back.
  Implemented as a roving tabindex over lines (audit A4); the composer shows the mode line.
- **Message states** (trust P3): queued = cloud icon + word *queued* (audit U4); sent shows nothing;
  on hover/focus of your own line the path popover (Sealed for… · In the drop on {server}, held 14
  days · Read? "rainshadow can't know…"); failed = red rock with Retry / Discard.
- **Reactions** (calm P9, audit A9): chips name nicks up to 3 ("🌊 blackberry, granny"), then counts;
  aria-label lists everyone.
- **Files** (trust P10): expiry sentence on the card; after expiry "Gone from the server on 23 Dec".
- **Edits:** `(edited)` tooltip "Everyone who received the original still has it."
- Empty states (identity P8) teach where things live and who can read them.

## 4. Composer (calm P7, trust P1, keys P4, nav P5)
- Hairline style, no glowing box; focus brightens the hairline (keep a visible focus indicator).
- Prompt chip `tahlequah@jpod` tinted with the network colour.
- **Audience line** above: "Sealed for blackberry, ruffles, granny and you" + right-side fact ("nobody else on
  jpod knows #offshore exists" / "anyone on jpod can join and read from then on" / "only
  blackberry"); > 6 people → "Sealed for 23 people · who?".
- **Command receipt** above when the input starts with `/` (keys P4): argument pills, ready state,
  rows *what happens · who sees what · the person affected · what the server sees · undo*, fix-up
  actions. Text comes from the command catalog (C19); commands without catalog text show signature
  + usage only. ⇥ next argument / completion.
- Hints under it: `↩ send · ⇧↩ new line · / commands`; offline: "offline · sends when the server is back".
- ARIA 1.2 combobox for autocomplete (audit A7).

## 5. Navigation and keys (keys P1, P2, P5, P8; nav P1, P7, P9)
- ⌘0 Catch-up · ⌘1–9 buffers · ⌘[ ⌘] back/forward · ⌥A next for-you · ⌥⇥ previous buffer ·
  ⌥↑↓ select line · ⌘⇧L Who can read · ⌘⇧D Letter/Log · ⌘F find in buffer · ⌘⇧F search all ·
  ⌘K jump or run · ⌘/ keys sheet · F6 regions · Esc closes/clears.
- **Keys sheet** (⌘/): Mac | terminal | command columns, generated from one table shared with
  `help.rs::KEYS` where practical.
- **Palette** (keys P5): wider, results + details pane (signature, examples with real nicks, who can
  run it, recipient sees, server sees, undo, terminal equivalent), key hints on rows, recents, digits →
  buffer. Search entries group by network with the honesty footer (nav P9).
- **Catch-up** (nav P1, needs C14): one column per network (stacked when > 2): For you cards with
  inline reply, Also here (one line per buffer), Notices (status buffer content), "Done here", "Mark
  all read", Everything / For you only, j/k/r/↵/e keys. Footer "Reading here marks lines read on this
  Mac only. Nobody is told."
- **Notify levels** (nav P7, C17): all / for you / quiet per buffer; highlight words per network.
- **Follow threads** (nav P4, C15): auto-follow when you start or reply; manual toggle; followed
  threads feed For you and Catch-up.
- **Echo toasts** (keys P6 minus undo): after a GUI action with a slash form, toast "✓ Filed #shallows
  under projects · same as typing `/group projects`".

## 6. Trust surfaces (trust P5–P9)
- **Details** sheet (replaces ⚙): tabs *Who sees what* (matrix with sentences, dots never alone) ·
  *Members* · *Files* · *Settings* (today's channel settings unchanged). Tag explanation, retention.
- **What the server sees** (network ⋯, Details link, `/privacy server`): never sees / can see, your
  last message as the server holds it (from dev-info-safe data), operator-promise callout; tabs
  network (§13.1) and This Mac (at rest, notification previews, backups).
- **Compared marks** (C18, `/verify <nick>`): local only, shown in Who can read, nick card, pickers;
  resets loudly on fingerprint change. Never call it "verified" or "trusted" in UI copy.
- **Add to channel** preview (trust P8).
- All trust copy lives in one module per client keyed to the protocol version, with tests that fail
  on a protocol bump (trust risk 1).

## 7. Getting in (audit P3, P4; trust P7)
- **First run:** left column journey (paste → check → they let you in), right column one task. One
  smart paste field: links self-identify (`/join?` vs `/create?`). Step 2: inviter fingerprint large,
  grouped, "read it out loud", nick with live preview line. Step 3: full waiting room (timeline, minute
  granularity, Cancel, Wait in the background, set a passcode meanwhile). First run stays until
  `network_joined` (audit F1). Server help behind "I run a server".
- **Invite sheet:** (1) Who is it for? local note (C20) + three facts; link minted only on "Create
  invite link" (audit U2). (2) Copy link | read your fingerprint, side by side; then trust's steps
  (request arrived as "granny" → compare → mark compared). (3) Invites list: note, made, used/not used,
  Revoke (C9).

## 8. Offline (calm P8, identity weather banner, audit A5)
- No banner for short outages: horizon shows rain, sidebar band rain icon, composer hint, queued lines
  with cloud + *queued*. Banner after 2 minutes or immediately on hard failures (bad link, refused):
  rain colour, "jpod is out of reach · trying again in 8 s · 2 messages waiting", Try now.
- The countdown is **not** in a live region; announce only offline / back online / queued count.

## 9. Accessibility floor (audit P1, P2) — do first
A1 sheet focus (`tabindex=-1` synchronous focus, then first field; `inert` on the shell), A2 Tab
rule (§0), A3 container breakpoints (member/right column hides < 900px, sidebar overlay < 700px, nick
above text in narrow columns), A4 roving focus (§3), A5, A6, A7, A8, A9, A10 (real words +
letter-spacing), A11 24px targets, A12 picker focus return + arrows, C1/C2 via tokens, U1–U5. Vocabulary
glossary (U5): IRC words where people type them (`/query`), plain words in labels ("Direct messages"
→ just nicks; "drop" only in the message-path popover where it's explained).

## 10. Mock backend
Fix: seeded notices use the seed clock, not `Date.now()` (mock.ts:436); inviter fingerprint comes from
the link and stays the same through the join (mock.ts:895). Extend the mock for every new event/query.

## 11. Core additions (local only; no protocol or server change)

| # | What | Used by |
|---|---|---|
| C14 | **Persisted read positions** per buffer (survive restart) + the local time of the previous `mark_read`; `since(buffer, marker)` / `catch_up()` query returning per-buffer new lines, for-you items with reasons. | unread line wording, Catch-up, For you, TUI hotlist |
| C15 | **Followed threads**: local set per buffer (auto: started or replied; manual `/follow [msgid]`, `/unfollow`), new-reply counts, events. | For you, Catch-up, thread header |
| C16 | **Member-change events with actor and reason** for adds, joins, leaves, kicks/removals (incl. "removal in progress" → done), as `ChatLine` kind `seam` (or equivalent) in channel history. | seams in both clients |
| C17 | **Notify levels** per buffer (all / you / quiet) + **highlight words** per network folded into `mentions_me`; `/notify`, `/highlight add|del|list`. | sidebar, notifications, TUI |
| C18 | **Compared marks**: local table (network, member id, fingerprint, date); `/verify <nick>`, `/unverify`; event when a compared member's fingerprint changes. | Who can read, nick card, TUI nicklist ✓ |
| C19 | **Command catalog effect text** in `rainshadow-commands`: per command `effect`, `seen_by`, `server_sees`, `undo` (reversible / irreversible + inverse), keyed to SPEC §7.4/§8/§13, snapshot-tested; start with the destructive and membership commands (kick, invite, part, network leave/kick, mode, topic, nick, group, close, react, edit, delete), the rest signature-only. | receipt (GUI), one-line preview + `/help` (TUI), palette |
| C20 | **Invite notes**: local note per invite id; `/network invite [note]`, shown in `invites()`. | invite sheet, TUI |
| C21 | **Message path info**: for own lines, seal time and server/TTL already known → expose as a query (`message_path(msgid)`) for the popover and TUI `/why`. | trust P3 |

Local stores must open old data dirs without loss (new tables/files default empty); never refuse an
existing data dir for this phase.

## 12. TUI follow-through
- Buffers numbered from 0 (status); `[tahlequah@jpod]` prompt; network bands as coloured separators
  with "as tahlequah @"; no presence glyph on queries; closed channels show the tag.
- Hotlist with reasons in the status bar: `[for you: 5 blackberry, 1↳ join slot, 6 #watch]` then dim
  numbers; Alt-A jumps; Alt-< back.
- Selection mode gains single letters r t + e y u i (same as GUI).
- Runs as an option (blank nick column on continuation lines); unread divider "── 3 new since 18:20 ──"
  in the accent, never red; weather fold of joins/topic with a key to expand; seams with consequence
  line; thread hint sentence; mentions highlight the nick word.
- Nick ramp as truecolor when `COLORTERM=truecolor`, nearest xterm-256 otherwise; semantic colours
  (alpenglow 216, rain 146, sage, red rock 204).
- Offline wording "offline · 1 waiting"; queued lines say *queued*.
- Audience in the status bar `[sealed → blackberry ruffles granny +you]`.
- Commands: `/catchup` buffer (Alt-0 opens), `/done [network]`, `/follow`, `/unfollow`, `/notify`,
  `/highlight`, `/verify`, `/why <msgid>`, `/privacy [server|network|here]`, `/next`, `/back`;
  receipt as one dim preview line above the input + `/help <cmd>` prints the catalog text;
  `/network invite [note]` prints the steps and fingerprint in groups of four.
- Keep `--fake` working and its data in step with the GUI mock.
