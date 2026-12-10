# Navigation and attention: a map, a hotlist, and a place to catch up

*Slug `nav`. Lens: information architecture, navigation, attention.*

## Thesis

A rainshadow user has a handful of networks, each with a few people and a few buffers. Their question on
opening the app is not "which channel do I want?" but **"what happened while I was away, and does any of it
need me?"** Today the app answers with a Slack-shaped tree of headings and badges and leaves the rest to the
user. I propose splitting **where things are** from **what needs you**. Where things are: a stable,
numbered buffer rail, weechat-style, where each network is a visibly separate self ("jpod, as tahlequah").
What needs you: a short **For you** hotlist (DMs, mentions, replies, threads you follow) and a **Catch-up**
view that becomes home (⌘0). Everything is built from what this Mac already holds, so no presence, read
receipts or server search, and the UI says so.

![Recommended layout](layout-dark.png)

## Diagnosis (current GUI)

1. **The tree is the Slack part.** `dark-general.png`: jpod has 4 buffers under 4 layers of headings
   (network, "Channels", group "Projects", "Direct messages"), so 9 sidebar rows for 5 destinations.
   "Channels / Direct messages" sections are Slack's model; IRC clients just list buffers. (`Sidebar.svelte`)
2. **Badges don't say why.** `shallows 1`, `watch 1` and `blackberry 1` are the same shape. Mention and unread
   differ only by colour, and nothing tells a DM from a mention from a thread reply. Every unread channel
   gets a number, which turns a calm channel of trusted friends into a counter to clear.
3. **Threads are invisible from outside.** `light-thread.png`: the only way into a thread is its root's
   `↳ 2 replies` link. A new reply in a thread I started marks nothing in the sidebar. The thread panel also
   *replaces* the nicklist, so the right column swaps meaning.
4. **Identity per network is underplayed.** Nicks are per network and unlinked (SPEC §1), but my nick shows
   only in the composer's `[tahlequah]`. The title bar says `#general` without the network. With two networks
   and two `#general`s, nothing at the point of sending says which self is speaking.
5. **The nicklist is 240px for five names** (`dark-general.png`, `NickList.svelte`): about 19% of the window
   permanently, for a list that rarely changes.
6. **A presence dot with no presence.** The `●` before `blackberry` (`Sidebar.svelte`, query rows) reads as
   "online". The protocol has no presence (SPEC §0.2), so the UI hints at something it can't know.
7. **Hidden numbers and hidden status.** ⌘1–9 jump by sidebar order, but the numbers appear nowhere. The status
   buffer (global notices, errors) is only on ⌘0 and the Window menu; the palette (`dark-switcher.png`)
   lists it among networks as "status · global notices".
8. **No catch-up.** Opening the app lands in the last buffer. The "new messages" divider works per buffer,
   so catching up means visiting each bold row in turn.

## Principles

1. **The map stays still; attention moves.** Buffer positions are stable (numbered, never re-sorted by activity).
   Activity goes in a separate, short list that empties as you deal with it.
2. **Chrome in proportion to content.** Few people, few buffers: no section headings for 2–3 items, no
   permanent panels for 5 names.
3. **Every network is a separate self.** Wherever you read or write, you can see which network and which nick
   you are.
4. **"For you" is narrow and explained.** Only DMs, mentions of my nick, replies to my lines, and new replies in
   threads I follow are loud. Each says why it is there. Everything else is a quiet dot.
5. **Only what this Mac knows.** Unread, follow, "last spoke" and search come from local history. Say so in
   the UI, and never imply presence or receipts.
6. **One model, two clients.** Every concept maps to something weechat users already know (hotlist, buffer
   numbers, notify levels, highmon), so the TUI can follow.

## Options considered

![Three models](options.png)

- **A · Tree, refined.** Keep the sidebar, polish badges. Cheapest, but it keeps the most Slack-shaped part of
  the app and fixes none of diagnosis 2–4.
- **B · Rail + For you + Catch-up (recommended).** Stable numbered rail with network bands, a hotlist above it
  and a catch-up home. Costs a little more learning (two lists in one column) and needs local read markers and
  follow state in core.
- **C · Network rooms.** One tab per network, nothing mixed. It separates trust domains best and is safe to
  screen-share, but cross-network attention shrinks to a number on a tab, and tabs per community are the
  workspace-switcher shape again. I keep its good instinct as a **scope filter** inside B: rail and catch-up
  can show one network only (⌘⌥1/2…, or click a band).

## Proposals

### P1 · Catch-up as home (⌘0)
**What.** A view, not a buffer, that opens on launch and on ⌘0. It shows everything since you were last here,
in **one column per network** (stacked when there are more than 2–3). Each column has: **For you** cards (DM
lines, a mention with one line of context, new replies in followed threads), with inline reply on the
selected card; **Also here**, one line per buffer (last speaker and line, count); **Notices**, which absorbs
the status buffer (server outages, late queued sends, joins, topic changes). "Done here" marks one network
read, "Mark all read" all of them. Keys: j/k, r reply, ↵ open buffer at that line, e done. An "Everything /
For you only" toggle hides the quiet rows.
**Why.** It answers the real first question in one screen. Per-network columns keep the two selves apart
while still showing both. Inline reply covers the "quick answer to a DM" case without a context switch.
**Mockup.** `mockup-catchup.html` → ![Catch-up](catchup-dark.png) (light: `catchup-light.png`).
**Impact H · Effort M.** New `CatchUp.svelte`; `App.svelte` (home routing, ⌘0); reuse `MessageLine.svelte`
in compact mode; `lib/state/app.svelte.ts` (since-marker, done per network). Core: **persisted read
positions** (the known gap "unread/mention counts reset on restart") and a `since(buffer, marker)` query.
Local only, no protocol change.

### P2 · The buffer rail: numbered, banded, flat
**What.** Replace the tree with one flat list per network under a **network band**: a ridge glyph in the
network's colour, the name, and on the right **"as tahlequah @"** (my nick there, `@` if op). Buffers carry their
number on the left (the ⌘1–9 / `/buffer n` index), `#` for channels and no glyph for DMs (IRC queries are
just nicks, in their nick colour). No "Channels" or "Direct messages" headings: DMs go after channels in the
same list. Channel groups become a faint inline divider ("projects ———") and fold only when the group has more
than ~5 channels. Order is stable (user can drag; numbers follow). Ordinary unread = bold name + small dot, no
count. Only For-you items get an amber count.
**Why.** Diagnosis 1, 2, 4, 6, 7. Numbers turn the list into a keyboard map. Dropping counts on ordinary
channels matches "calm, few people": a dot says "something's there", not "you're behind".
**Mockup.** `mockup-layout.html` (left column). **Impact H · Effort M.** `Sidebar.svelte` (rewrite of the
row and section markup), `app.css` tokens (`--net-*`), settings for per-network colour and order.

### P3 · "For you" hotlist at the top of the rail
**What.** Up to ~4 rows above the bands, each with the network's colour tick, a title (`blackberry · direct`,
`↳ stale join slot · #general`, `#watch · lpod`), a one-line reason (`1 new reply in a thread you
follow`) and the time. ⌥↓/⌥↑ walk it (they already mean next/previous unread). Rows leave the list once seen.
More than four → "+3 more in Catch-up".
**Why.** It is the weechat hotlist made legible: the attention queue is explicit and explained, so the rail
below can stay still. **Impact H · Effort S–M.** `Sidebar.svelte` (new section), state from core's
`mentions_me` (C3) plus thread follow (P4).

### P4 · Threads as first-class
**What.** You **follow** a thread automatically when you start it, reply in it, or are mentioned in it, and
manually via "✓ following" in the thread header. New replies in followed threads show in For you and
Catch-up. A thread root shows `↳ 3 replies · 1 new · following`. The thread panel gets ⤢ **open as buffer**
(a full-width view, like the TUI's `/thread`), and it no longer swaps the nicklist out (see P6), so the right
column always means "thread".
**Why.** Diagnosis 3. In small groups threads are where decisions happen; today they're only reachable by
scrolling to the root. **Mockup.** right panel of `layout-dark.png`. **Impact H · Effort M.**
`ThreadPanel.svelte`, `MessageLine.svelte` (root chip), state. Core: a local `followed_threads` set per
buffer and a "new replies since" count. Client-local, and no peer learns you follow anything.

### P5 · Network identity everywhere you speak
**What.** A per-network colour (picked locally from a small palette that avoids the mention amber; never sent
anywhere) used in four places only: the rail band, the For-you tick, the title-bar breadcrumb (`jpod /
#general`), and the composer prompt, which becomes `tahlequah@jpod` on a tinted chip. Palette, catch-up and
notifications always qualify buffers with their network (`#watch · lpod`). They do it always, not only
when names collide, in the same spirit as tags never depending on your other channels (SPEC §8.2a).
**Why.** Diagnosis 4. Sending in the wrong network is the one navigation mistake here that has real
consequences. **Impact H · Effort S.** `TopBar.svelte`, `Composer.svelte`, `Sidebar.svelte`, palette rows in
`lib/palette.ts`, notification titles (bridge).

### P6 · Roster in the title bar, not a permanent column
**What.** Members become a compact roster pill in the title bar (`@tahlequah @blackberry ruffles scarlet granny`,
ops first, in nick colours). It collapses to "ruffles, scarlet +6" past ~8 names, and a full list panel is still
available (⌘⇧L) for bigger channels. Clicking a nick opens a card: fingerprint, **last spoke** (from local
history), other channels you share, Message / Mention / Whois. The card says plainly: *"From this Mac's
history. rainshadow has no presence: nobody, the server included, knows who is online."*
**Why.** Diagnosis 5 and 6. It gives 240px back to the conversation and the thread, and "last spoke" is an
honest replacement for presence. **Mockup.** `layout-roster.png`. **Impact M · Effort S.** `TopBar.svelte`,
`NickList.svelte` (becomes popover + optional panel), `App.svelte` grid.

![Roster card](layout-roster.png)

### P7 · Notify levels and highlight words
**What.** Per buffer: **all** (default for DMs and small channels), **for you** (only mentions and followed
threads are loud; the dot stays), **quiet** (no dot, the name dims, it shows in catch-up as a count only; see
`#songs`). Plus optional highlight words per network (e.g. your real name, a project). Set from the channel ⚙
or `/notify all|you|quiet`.
**Why.** Few people still have one chatty channel. This is weechat's `notify` property, not a mute-shame
system. **Impact M · Effort M.** Channel settings dialog, `Sidebar.svelte`; core extends C3 mention
detection with highlight words so both clients agree.

### P8 · Names, tags and DMs
**What.** Closed channels always show the tag, set in dim monospace right after the name (`offshore~n7edv4`), so
the eye reads the name and the tag still disambiguates. A closed channel gets a faint "closed" label in the rail (full explanation on
hover) instead of a 🔒, because the lock suggests "more encrypted" (GUI.md §2.5 already warns against that).
DMs: no glyph, nick colour. Same nick in two networks: the whois card and catch-up notices say they are not
known to be the same person, with "Compare fingerprints".
**Impact M · Effort S.** `Sidebar.svelte`, `TopBar.svelte`, whois card.

### P9 · Search that admits its limits
**What.** ⌘F searches the open buffer. ⌘⇧F (or typing in ⌘K and choosing "Search messages for '…'")
searches all local history, results **grouped by network band**, with a scope chip and a footer: "Searched
what this Mac has stored (since <oldest line>). There is no server search." **Impact M · Effort M.**
Palette, new results view; core `search` (C7) with a network filter.

## TUI follow-through

Carries over directly:
- **Buffer numbers and stable order** are already weechat's model; keep the TUI's `direct messages` divider
  as the one exception to "no headings" if users like it. Show the network band as a coloured separator line
  with `as tahlequah @`.
- **Hotlist**: the status bar's activity list becomes `[for you: 5 blackberry, 1↳ join slot, 6 #watch]` with the
  same three reasons, then dim numbers for plain activity. Alt-A jumps through it, as in weechat.
- **Catch-up**: a `catch-up` buffer (weechat users know this as highmon), opened at start and by Alt-0,
  grouped by network with `/reply`-able msgid prefixes; `/done [network]` marks read.
- **Follow, notify levels, highlight words, persisted read positions** live in core, so both clients agree.
  `/follow [msgid]`, `/unfollow`, `/notify all|you|quiet`, `/highlight add <word>`.
- **Prompt** `[tahlequah@jpod]`.

Shouldn't carry over:
- The roster pill: terminals have the width convention of a right nicklist and keyboard toggling. Keep the
  nicklist and toggle it.
- Per-network colours beyond the separator and prompt: 16-colour terminals can't spare more.
- Inline reply boxes in catch-up: in the TUI, `/reply <id>` from the input line is the native form.

## Risks and open questions for the owner

1. **Is "catch-up as home" right for you?** Some people want to land where they left off. Proposed default:
   catch-up when there is anything for you, otherwise the last buffer, with a setting.
2. **Removing counts from ordinary channels** will feel odd to anyone used to clearing numbers. I think it's
   right for a calm app, but it is a taste call.
3. **Two trust domains on one screen.** Catch-up shows both networks side by side, which matters when screen
   sharing. The scope filter (one network only) mitigates; should it be remembered per window?
4. **Core work is real.** Persisted read positions, thread follow state, a "since" query and highlight words
   are core items (local only, no protocol or server change). Without persisted read positions, catch-up
   after a restart is wrong, which is worse than no catch-up.
5. **Auto-follow rules** (start, reply, mentioned) could be noisy in a busy thread. Is "mentioned in it" too
   eager?
6. **Network colour is local.** Two people's screenshots will show different colours for the same network.
   That's fine, but don't let it look like a shared, server-known property (no colour in invites).

## Files

- `PROPOSAL.md`: this document
- `mockup-layout.html` → `layout-dark.png`, `layout-light.png`, `layout-roster.png` (`?light`, `?roster`)
- `mockup-catchup.html` → `catchup-dark.png`, `catchup-light.png`
- `mockup-options.html` → `options.png`
- `render.cjs`: `node render.cjs [prefix]` re-renders the PNGs at 1280×800
