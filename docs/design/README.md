# GUI redesign: six proposals and a recommendation

**Status: built.** The owner asked for all six combined, without the serif channel title. The
combined spec is [`REDESIGN.md`](REDESIGN.md) and it is implemented in both clients (phase R).
Screens after the redesign: [`after/`](after/) (same scenes as [`current/`](current/), which is
now the "before"), plus per-builder screens in [`build/`](build/).

**To compare the original proposals visually, open [`compare.html`](compare.html)** (`open docs/design/compare.html`): every
proposal's screens side by side, with the table, agreements, conflicts and decisions on one page.

December 2026. The owner asked for a much better desktop GUI and stepped aside, so that the
redesign wouldn't drift toward Slack, the only chat app they know well. Six designers each took one lens
and worked independently from the same brief ([`BRIEF.md`](BRIEF.md)) and the same baseline
screenshots ([`current/`](current/)). Every proposal has a `PROPOSAL.md`, self-contained HTML mockups
(open them in a browser) and 1280×800 renders.

| Proposal | Lens | Start with |
|---|---|---|
| [calm](proposals/calm/PROPOSAL.md) | reading-first conversation view | `channel-dark.png`, `thread-light.png` |
| [keys](proposals/keys/PROPOSAL.md) | keyboard-first, IRC heritage as the edge | `compose-dark.png`, `main-dark.png` |
| [trust](proposals/trust/PROPOSAL.md) | privacy and audience made legible | `channel-dark.png`, `server-light.png` |
| [nav](proposals/nav/PROPOSAL.md) | navigation and attention | `layout-dark.png`, `catchup-dark.png` |
| [identity](proposals/identity/PROPOSAL.md) | visual identity and design tokens | `main-dark.png`, `styleguide.png` |
| [audit](proposals/audit/PROPOSAL.md) | usability and accessibility, first run, invites | the findings table, `mockup-first-run-2-link-read.png` |

The rest of this page is the lead's synthesis: where the six agree, how the conflicts are resolved,
and a phased plan.

![identity: main view](proposals/identity/main-dark.png)

## What they agree on (adopt)

Several designers reached these independently, from different lenses:

1. **No presence dot on DMs** (trust, nav, identity, audit). The green `●` before `muninn` reads as
   "online", and the protocol has no presence. Replace it with nothing or a nick-coloured initial.
   Use "last spoke", from local history, where a hint is useful.
2. **The tag replaces the padlock** (trust, keys, nav). 🔒 next to `nest~n7edv4` suggests "more
   encrypted" and makes `#general` look less safe. Everything is end-to-end encrypted. A closed channel
   is marked by its faint mono tag and the word *closed* where space allows.
3. **Unread is not an alarm** (calm, identity, nav). Drop the red "new messages" rule. Say "3 new since
   18:20". Counts only for things that are *for you* (DMs, mentions, followed threads); ordinary unread
   gets a dot.
4. **Numbered buffers** (keys, nav). ⌘1–9 already exist but the numbers aren't shown. Show them,
   number status 0 in both clients, and drop the "Channels / Direct messages" headings, the most
   Slack-shaped part of the sidebar.
5. **Your network self is visible where you speak** (nav, trust, keys): `huginn@corvidae` in the
   prompt and `corvidae / #general` in the title.
6. **Offline is weather** (calm, identity). It's a normal state with an outbox, not an emergency. Use a
   calm blue-grey, the moon/rain horizon at the foot of the sidebar, and a delayed banner. Red only
   for "failed for good".
7. **A serif for places** (calm, identity). New York (`ui-serif`, system font, nothing to bundle) for
   channel titles, network names, day headings and empty states. It's the single most un-Slack thing
   in the set.
8. **Mentions highlight your nick, not the row** (calm, identity, audit), plus a text cue for screen
   readers.
9. **The keyboard and the TUI lead** (keys, audit, nav). The audit's "message actions are mouse-only"
   finding and keys' select mode are the same fix.

## Conflicts and how they're resolved

| Question | Positions | Resolution |
|---|---|---|
| Accent colour | calm: periwinkle for unread, amber for mentions. identity: one warm *alpenglow* that always means "you", rain blue for server weather | **identity's system.** It has measured contrast, kills the four-ambers collision, and calm's wording ("3 new since you stepped away") works in any colour. |
| Right panel | calm: members as a header popover. nav: a roster pill plus a nick card. trust: a permanent "Who can read" panel | **Closed by default.** The title bar carries trust's kind pill ("closed · 4 can read") and nav's roster. ⌘⇧L opens trust's **Who can read** panel, which replaces the bare nick list. Threads use the same column, at calm's wider 468px. |
| Where "what needs me" lives | keys: a status line above the composer. nav: a For-you section at the top of the rail | **nav's For-you section in the GUI, keys' status line in the TUI.** One place per client. ⌥A jumps to the next item in both. |
| ⌥↑/⌥↓ | GUI today: next unread. TUI and keys: select a line | **Select a line in both clients** (it's the keyboard fix for audit A4). Next activity moves to ⌥A. Fallback for ⌥ on non-US keyboards is an open decision. |
| Default density | calm: Letter (runs, 66ch). keys/IRC: one line per message | **Ship calm's Letter and Log modes, ⌘⇧D to switch.** The default is the owner's call (below). Cozy can wait. |
| Padlock in identity's mockup | identity drew 🔒 on `nest` | **Superseded** by agreement 2. |
| Composer | calm: a hairline. trust: an audience line above it. keys: a command receipt above it | Hairline composer. Above it, one slot: the **audience line** normally, replaced by the **command receipt** when the input starts with `/`. |

## The Slack check

The combined direction has no workspace rail, no Channels/DMs sections, no aubergine, no presence, no
read ticks and no Slack vocabulary. What stands in its place is rainshadow's own: numbered
buffers and `/commands` with live previews (IRC), a warm-on-night palette with a serif and a ridge line
(the place), and audiences, seams and "what the server sees" (the protocol). Catch-up is the one
broadly common pattern (most chat apps have an unread view). It's kept because it answers the real
first question, and its per-network columns and "why it's here" labels aren't borrowed from anyone.

## Plan

**Phase 0: the floor (about a week, client only).** Everything in audit P1, which needs no bridge changes:
- A1, sheet focus and an inert shell
- A2, the Tab trap
- A5, the live-region countdown
- A6, reduced motion
- A7, comboboxes
- C1/C2, contrast, superseded by identity's `tokens.css` if Phase 1 follows straight away
- U1, the presence dot
- the padlock → tag change
- a non-red unread line
Also fix the mock's random inviter fingerprint and notice timestamps (below).

**Phase 1: look and read (client only).**
- From identity: `tokens.css`, the icon set (`icons.svg`), the nick ramp (same hash as the TUI), the serif, the ridge and horizon, empty states.
- From calm: runs, the reading column, the weather line, Letter and Log densities, the thread margin.
- From audit: A3/P2, the responsive shell for 200% zoom.

**Phase 2: navigation and flows (client only).**
- nav's numbered rail with network bands, For-you and the roster.
- keys' select mode and the shared keymap (⌘/ sheet, `/next` `/back`).
- audit's first run (one paste field, a fingerprint read aloud, a waiting room) and invite sheet (mint on request, local "for whom" notes, revoke).
- trust's audience line, honest message states and file expiry text.

**Phase 3: needs core work (local only, no protocol or server change).**

| Feature | Core needs |
|---|---|
| nav **Catch-up** as home, For-you after restart | persisted read positions + a `since` query |
| nav **followed threads** | local follow set + new-reply counts |
| trust **membership seams** | member-change events with actor and reason, for leaves too |
| trust **compared** marks | small local table: network + member + fingerprint |
| keys **command receipt** and palette preview | `effect`, `seen_by`, `server_sees`, `undo` fields in the `rainshadow-commands` catalog, shared with the TUI |
| trust **Details** and **What the server sees** | copy keyed to the protocol version, with tests that fail on a bump |
| nav **highlight words** and notify levels | extend mention detection (C3) |

**Later, unproven:** split panes (keys P7), ⌘Z undo for reversible commands (keys P6), Cozy density.

## Decisions for the owner

1. **Default density:** Letter (calm, fewer lines, easier to read) or Log (today's IRC line)? Or ask once on first run?
2. **Serif in the title bar and sidebar?** The boldest visual call. Both visual designers back it.
3. **Catch-up as home on launch,** or only when something is for you (nav's suggested default)?
4. **⌥ shortcuts on non-US keyboards** (⌥A types å): let ⌥-letters type when the composer has text, or use ⌃ chords on the Mac?
5. **Tab in an empty composer** moves focus (audit, for accessibility) instead of completing. Acceptable?
6. **How loudly to admit the leaks.** Trust's "What the server sees" says plainly that the server can link devices sharing a group, and that "no IP logs" is the operator's word. Recommended: yes, it's the product.
7. **Counts only for things that are for you:** no numbers on ordinary unread channels.

## Found along the way

- **Real bugs, verified in code:**
  - A1, the Invite sheet doesn't take focus: `Dialog.svelte` focuses at mount, before the async content exists.
  - A2, Tab is always swallowed: `Composer.svelte:250`.
- **Keymap conflict, verified:**
  - ⌥↑ is buffer navigation in the GUI (`App.svelte:150`) but line selection in the TUI (`app.rs:1560`).
  - ↑ in an empty composer edits your last message in the GUI but walks history in the TUI.
- **Mock-only, not real bugs:**
  - In `current/dark-general.png`, 19:41 join/topic lines sit above 18:43 messages because `mock.ts:436` stamps seeded notices with `Date.now()`.
  - The inviter fingerprint changes between join steps because `mock.ts:895` calls a random `fp()`. The real core uses the fingerprint stored from the link (`usability.rs:430`).

## Re-rendering

Each proposal folder has `render.cjs` (`node render.cjs`), which uses Playwright from
`apps/rainshadow-desktop/node_modules`, so run `pnpm install` there first. The calm and identity renders use
WebKit, because only WKWebView resolves `ui-serif` to New York. Baseline screenshots:
`SCREENS_DIR=$(git rev-parse --show-toplevel)/docs/design/current pnpm e2e screens --project=chromium`
from `apps/rainshadow-desktop`.
