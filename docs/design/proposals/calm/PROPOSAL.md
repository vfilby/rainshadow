# calm: the lee side

*A reading-first rainshadow. Designer slug: `calm`.*

## Thesis

rainshadow is for a handful of people who trust each other. Their channels have one conversation
at a time, written in whole sentences, often read hours later. The app should feel like reading
letters at a desk, not like watching a dashboard. So the conversation becomes a **reading column**:
a capped line length, real line-height, one name per run of messages instead of one per line, and
everything that isn't somebody talking (joins, topic changes, timestamps, msgids, chrome) set back
by a full step. Unread and mentions are announced with light, not alarm: a periwinkle
**horizon** with a faint first-light wash below it, and lamplight amber for your own name. The
weather metaphor stays in the vocabulary of state ("connected", "offline · 1 waiting", a small
range glyph that gets rain on its windward side when you're cut off) and never becomes
decoration. IRC density is still there for anyone who wants it, as a density mode rather than
the default.

![#general, dark](channel-dark.png)

## Diagnosis (current GUI, through this lens)

Reference: the pre-redesign baseline screenshots `dark-general.png`, `light-thread.png`, `dark-markdown.png`,
`dark-offline-queued.png` (no longer kept).

1. **Every line repeats the full IRC frame.** `HH:MM  nick  text` on every line
   (`MessageLine.svelte`, `.main` grid) means blackberry's two-line thought shows `blackberry` twice and
   two timestamps. With five people the names carry no information after the first; they are
   visual noise that the eye re-parses on every line.
2. **The text has no measure.** Message text runs the full pane width (`dark-general.png`: a
   line can reach 640px at 1280 wide and over 1000px with the nicklist hidden). Long lines at
   13px/1.4 are tiring to read and make wrapped paragraphs look like walls.
3. **The nick column is the loudest thing on screen.** Right-aligned, bold, saturated (`--nick-*`
   12-hue palette) in a 10ch column. The eye is pulled to the left edge of the content instead of
   the content.
4. **Unread uses alarm colours.** The "new messages" divider is `--danger` red (`MessageList.svelte`
   `.divider`), mentions flood the row with amber plus a 3px bar
   (`MessageLine.svelte` `.line.mention`). Neither is urgent in a five-person room.
5. **System lines get the same weight as speech.** `--> tahlequah joined`, `-- topic: …` occupy full
   rows with timestamps and marker glyphs in the nick column (`dark-general.png`, rows 1-2). In
   the same screenshot they also sort *above* earlier messages under "Today" (19:41 before 18:43),
   worth checking (mock data or ordering).
6. **Chrome competes with content.** Count pills on every channel (`Sidebar.svelte`), a bordered
   composer with a glowing focus ring, a five-icon title bar, a permanent nicklist for five
   people, and a full-width offline banner across the top of the window
   (`dark-offline-queued.png`) that shouts about a state the queued-message glyph already shows.
7. **Threads open into a cramped second log.** The thread panel (`ThreadPanel.svelte`, 360px with
   a 6.5em nick column) reflows the root into a narrow three-line block and gives it the same
   weight as the replies (`light-thread.png`).

## Principles

1. **Speech first, everything else a step back.** Message text is the only thing at full
   contrast. Names, times, events and controls are dimmer and smaller, or show on hover.
2. **A measure, not a width.** Text never runs wider than about 66 characters. Spare width becomes
   margin, not longer lines.
3. **Name the run, not the line.** Consecutive messages from one person within 5 minutes form a
   run with one name and one time.
4. **Light, not alarm.** Unread is periwinkle (the rain colour), mentions are amber lamplight on
   the name, never red, never a flooded row. Red is reserved for "this did not send".
5. **Weather is a vocabulary, not a theme.** Copy and one glyph carry the metaphor
   ("connected", "offline", rain on the range). No clouds, no illustrations in the chat.
6. **IRC is a density, not a costume.** Log mode keeps the IRC columns for anyone who wants them,
   with the same quiet colours. The model stays IRC everywhere: nicks, `#channels`, `/commands`,
   the `[nick]` prompt.

## Proposals

### P1. Reading column and runs
**What.** Center a column of `66ch` text plus a 64px time gutter in the message pane. Group
consecutive lines from one sender (gap under 5 min, no day break, no event in between) into a
**run**: name and time on a small header line above, lines below with 3px between them and 16px
between runs. Body 14.5px / 1.55 SF Pro Text (`--font-read`, a setting can switch it to a serif
or to mono). The time of every line shows in the gutter on hover. Hover actions become a small
word toolbar above the line's end (Reply · React · Edit · Mark unread · `#6b0fd9`), not icons
floating over the text.
**Why.** The biggest readability gain: fewer repeated tokens, a comfortable line length.
**Mockup.** [mockup-channel.html](mockup-channel.html), `channel-dark.png`.
**Impact** H · **Effort** M · **Touches** `MessageList.svelte` (run grouping next to the existing
`dayKey` logic), `MessageLine.svelte` (run-head vs continuation variant), `app.css`
(`--measure`, `--font-read`, spacing tokens).

### P2. Density modes: Letter, Cozy, Log
**What.** View ▸ Density (⌘⇧D cycles): **Letter** (P1, default), **Cozy** (name leads the first
line of a run with a hanging indent, 13.5/1.5) and **Log** (today's IRC line, one per message,
but with ghost timestamps, no row tints and the same horizon/weather line). It replaces the
current "message font: proportional/monospace" setting; mono becomes a font choice in any
density. Saved globally with a per-buffer override (a busy `#watch` can be Log while `#general`
stays Letter).
**Why.** The calm default shouldn't cost the IRC regulars their density. One switch, not a
second app.
**Mockup.** [mockup-density.html](mockup-density.html), `density-dark.png`.
**Impact** H · **Effort** M · **Touches** `MessageLine.svelte`, `MessageList.svelte`, settings
dialog in `dialogs/`, `app.css`.

![densities](density-dark.png)

### P3. The horizon: unread without alarm
**What.** Replace the red "new messages" rule with a periwinkle horizon that says something
useful: "3 new since you stepped away at 18:20" (the time comes from local `mark_read` state;
no server knowledge needed). Lines below it get a faint left-to-right wash and a hairline in the
margin. The wash fades once the buffer has been visible for a few seconds and you've scrolled
to the bottom, the same moment `mark_read` already fires. Thread roots with new replies say
"· 1 new" in the thread hint, also periwinkle.
**Why.** Unread in a five-person room is an invitation, not an incident. A sentence orients
better than a red line.
**Mockup.** `channel-dark.png` (middle), `thread-dark.png` (margin, "1 new").
**Impact** M · **Effort** S · **Touches** `MessageList.svelte` (`.divider`), `MessageLine.svelte`,
`app.css` (`--accent-wash`).

### P4. Mentions as lamplight
**What.** A mention highlights *the word* (your nick) with an amber tint and puts a 2px amber
hairline in the margin. No row background. The sidebar shows mentions as `@1` in amber text,
and plain unread as a small dot plus a brighter name, no pills. Counts only appear for mentions
and DMs (the dock badge rule already works this way, GUI.md §5).
**Why.** Your name is what you scan for; highlight exactly that. Pills on every channel turn the
sidebar into an inbox.
**Mockup.** `channel-dark.png` (sidebar `blackberry @1`, blackberry's 18:45 line).
**Impact** M · **Effort** S · **Touches** `MessageLine.svelte` (`.line.mention`), `Markdown.svelte`
(wrap the matched nick in a span; core's mention detection, gap C3, gives the range),
`Sidebar.svelte`.

### P5. The weather line: events folded into one sentence
**What.** Consecutive joins, parts, nick changes and topic changes collapse into one small line
without a timestamp column: "◦ granny joined · blackberry set the topic to “…” 17:58". Click expands it
to the individual events. In Log density they stay one per line but dimmer.
**Why.** Membership churn is context, not conversation. Folding keeps it findable without
breaking runs.
**Mockup.** `channel-dark.png` (under the day heading), `density-dark.png`.
**Impact** M · **Effort** S · **Touches** `MessageList.svelte` (fold adjacent `notice` lines),
`MessageLine.svelte`.

### P6. Threads in the margin
**What.** The thread opens as a 468px **margin** beside the page (not a 360px log). The root is
set once, large (16px serif), as the subject of the margin; replies use the same runs as the main
column; a horizon marks new replies; the composer says "Reply to the thread" and its hint says
what happens: "replies stay here · #general sees the count". In the channel, the root gets a
periwinkle rail and its hint reads "3 replies · open in the margin →". Thread hints under roots
read as a sentence: "3 replies · ruffles, granny · last 18:51 · 1 new". All of this comes from the
reply graph the client already has (SPEC §8, `reply_count`, `threadNew`).
**Why.** A thread is a side conversation about one message; the root deserves to be read, not
squeezed. Naming who replied lets you decide whether to open it without opening it.
**Mockup.** [mockup-thread.html](mockup-thread.html), `thread-dark.png`, `thread-light.png`.
**Impact** H · **Effort** M · **Touches** `ThreadPanel.svelte`, `MessageLine.svelte`
(`.thread-link`), `MessageList.svelte`.

![thread, light](thread-light.png)

### P7. Quiet chrome
**What.**
- **Header**: channel name in the serif at 19px, topic underneath in faint text, members as a
  plain list ("tahlequah, blackberry, ruffles, scarlet, granny") when there are 8 or fewer, else "12 members".
  Clicking it opens the nicklist as a popover; the right panel is no longer open by default
  (⌘⇧L still pins it). Search and ⋯ remain; invite, new channel and settings move into ⋯ and the
  palette.
- **Sidebar**: networks as small caps, groups and "people" as italic serif sub-heads, closed
  channels marked with `◦` plus their faint tag (`offshore~n7edv4`), invite-only keeps its `✉︎`.
- **Composer**: a line to write on, not a box. Hairline above, `[tahlequah]` prompt in ghost mono,
  the key hints in small text below. No glowing focus ring; focus brightens the hairline.
- **Day headings** in italic serif ("Wednesday, 9 December").
**Why.** Every always-visible control costs attention on every read. The members list is the
nicklist's whole job for a small channel, and it fits in a sentence.
**Mockup.** all three.
**Impact** M · **Effort** M · **Touches** `TopBar.svelte`, `Sidebar.svelte`, `Composer.svelte`,
`NickList.svelte` (popover mode), `app.css`.

### P8. Offline as weather, not an alarm
**What.** Drop the top-of-window banner for short outages. Instead: the sidebar footer shows the
range glyph with a moon when connected ("connected · 6s ago", the local last-poll time) and
rain on its windward slope when not ("offline · 1 waiting"); queued lines sit in their run in
dimmer ink with "waiting to send" in small italic; the composer hint says "offline · sends when
the server is back". The banner (with Retry now) appears only after 2 minutes, or on hard
failures. Failed sends stay red with Retry/Discard; that is the one real alarm.
**Why.** The offline outbox is a feature: you can keep writing. The UI should say "it'll go when
it can" rather than "something is broken".
**Mockup.** `channel-light-offline.png`.
**Impact** M · **Effort** S · **Touches** `OfflineBanner.svelte`, `Sidebar.svelte`,
`MessageLine.svelte` (`.queued`), `Composer.svelte`.

![#general, light, offline](channel-light-offline.png)

### P9. Softer palette for long reading
**What.** Body text at `#e4dfcf` (moon, slightly softened) in dark and `#23263a` on moon paper
in light. Nick hues keep the TUI hash and hue (tahlequah stays orange, ruffles magenta) but drop
about 15% saturation and are only shown once per run. Code blocks lose their border and sit on a
4-5% tint. Reactions become inline words, "🌊 blackberry, granny", the nicks in place of counts up to
three people (counts past that), your own in periwinkle.
**Why.** Body contrast stays well above AA; what drops is the number of saturated colours.
**Impact** M · **Effort** S · **Touches** `app.css`, `MessageLine.svelte` (`.chip`),
`Markdown.svelte`.

## TUI follow-through

Carries over:
- **Runs** in the TUI as an option: continuation lines show a blank nick column (weechat's
  `prefix_same_nick` idea), which is the terminal form of P1.
- **The horizon**: the unread marker becomes `── 3 new since 18:20 ──` in the accent colour, not
  red; mentions highlight the nick word, not the whole line.
- **Weather line**: fold consecutive joins/parts/topic into one dim line, expandable with a key.
- **Thread hints** as a sentence: `↳ 3 replies · ruffles, granny · 1 new`.
- **Offline vocabulary**: status bar `offline · 1 waiting` instead of an error colour; queued
  lines dim with `(waiting)`.
- **Palette**: the softened 12 nick hues map to 256-colour codes the same way the current ones do.

Doesn't carry over: the measure (the terminal width is the user's choice), serif headings,
density modes (the TUI is always Log), the margin layout for threads (keep the TUI's thread
buffer), hover toolbars.

## Risks and open questions

1. **Fewer lines per screen.** Letter fits noticeably fewer lines than today (my estimate: a third fewer). Is Letter the
   right default, or should first run ask "Letter or Log?" once?
2. **Run grouping hides per-line times.** They show on hover and in Log. Is that enough for
   people who reason about message order during debugging (the cast here does)?
3. **Members in the header looks like presence.** It's the member list, not who's online, and
   the protocol has no presence. The header must never imply otherwise; if a list of names reads
   as "here now", fall back to "5 members".
4. **Serif.** New York is a system font on macOS (`ui-serif`), so no bundling. Is a second
   typeface too "editorial" for an IRC-rooted tool? It's used only for the channel title, day
   headings, the thread root and the `/me` stage direction.
5. **The horizon wording** ("since you stepped away at 18:20") needs the local time of the
   previous `mark_read`; if core only stores a cursor, it falls back to "3 new".
6. **Delayed offline banner** might hide a real misconfiguration for two minutes. Hard failures
   (bad link, server refused) should still show at once.

## Files

- `PROPOSAL.md` (this file)
- `mockup-channel.html` (`?theme=dark|light`, `&offline=1`) → `channel-dark.png`,
  `channel-light-offline.png`
- `mockup-thread.html` (`?theme=dark|light`) → `thread-dark.png`, `thread-light.png`
- `mockup-density.html` → `density-dark.png`
- `render.cjs`: `node render.cjs [filter]` renders the PNGs with Playwright WebKit (WKWebView's
  engine, and the only one that resolves `ui-serif` to New York).
