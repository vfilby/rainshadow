# Lee side: a visual identity for rainshadow

*Lens: visual identity and design system. Slug: `identity`.*

![Main view, dark](main-dark.png)

## Thesis

rainshadow should look like the place it's named after: the **lee of a mountain range after dark**.
The surfaces are the night sky and the near ridge, the text is moonlight, and there is **exactly one
warm colour, alpenglow, which always means *you*** (your focus, your mentions, your unread, your
primary action). Anything that comes from the windward side, the server, is **rain**: a calm
blue-grey, never an alarm, because here offline is a normal state, not an emergency. Type uses
three system voices: New York for places and quiet moments, SF Pro for the work, and SF Mono only
for *machine truth* (times, tags, fingerprints, ids). The mark leaves its tile and becomes one
recurring line, the ridge, which draws the start of every history, the empty states and a
**horizon** at the foot of the sidebar that doubles as the connection indicator. None of this needs
a single new server feature.

## Diagnosis (from the identity lens)

The current app is tidy and already avoids aubergine, but it has no identity of its own yet:

1. **The accent is borrowed.** `--accent: #8f9cf3` is a lightened blurple. On the indigo
   `--bg-chat: #0c1022` it reads as "generic dark chat app", closer to Discord than to the mark
   (`dark-general.png`: the selected row, the `@` op glyph and the thread link all share it).
2. **Warm colours collide.** Mentions (`--mention #e0a96d`), warnings (`--warn #e5a84b`), the
   unread DM badge and the huginn nick (ANSI orange) are four near-identical ambers. In
   `dark-offline-queued.png` the offline banner, the queued line and your own nick are the same
   colour, so nothing reads as more important than anything else.
3. **Nick colours are terminal colours.** The 12 slots are xterm ANSI at full saturation
   (`--nick-2 #e6cf6a`, `--nick-4 #f08f86`...). They're loud, uneven in lightness, and in light
   theme several sit near the 4.5:1 floor.
4. **Glyphs are ad hoc.** `TopBar.svelte` uses `⌕ ＋ ⚙ ✉ 👥`; `MessageLine.svelte` `↩ ☺ ✎ ◔ ◷`;
   `Sidebar.svelte` `🔒 ✉︎ ● ⋯`; `FileCard.svelte` `📄`; `Composer.svelte` `📎`. They come from
   four fonts, at different sizes and weights, and three of them are full-colour emoji
   (`dark-general.png`, the top-right cluster and the gold padlock).
5. **Faint text is too faint.** `--fg-faint #6a6b82` on `#0c1022` is 3.6:1 and it carries
   timestamps and notices, which are information.
6. **The mark only appears on the first-run screen** (`dark-first-run.png`), as a large tile with a
   letterspaced wordmark. Inside the app there's nothing of the place at all.

## Principles

1. **One warm light, and it's yours.** Alpenglow is the only warm accent. If something is orange,
   it's about you.
2. **The server is weather.** Offline, waiting to send and server notices are rain: visible, calm,
   self-clearing. Red rock is only for what failed for good.
3. **Mono means checkable.** Monospace marks identifiers a person or the protocol could verify,
   never decoration.
4. **The ridge is the motif, the tile is the icon.** The full mark introduces the app; inside it, the
   skyline is a single quiet line.
5. **Calm by construction.** Equal-lightness colour, no pulsing, nothing bounces; contrast is
   measured, not eyeballed (`node contrast.cjs`).

## Proposals

### 1. The lee-side palette (tokens.css)

**What.** A drop-in replacement for the colour block in `app.css`. Every existing variable keeps its
name; the file marks each one `= was <old value>`. New tokens: `--fg-muted` (the text floor),
`--link`, `--rain`, `--sage` (+ `-soft`), `--accent-strong`, `--rim`, `--elev-1/2`, `--scrim`.

| Role | Dark (lee night) | Light (lee day) | Replaces |
|---|---|---|---|
| sidebar / ridge | `#0d0f19` | `#ece5d4` dry grass | `--bg-sidebar` |
| messages / sky | `#141826` | `#faf7f0` paper | `--bg-chat` |
| text / moon | `#ece6d3` 14.2:1 | `#1b1d29` 15.6:1 | `--fg` |
| muted (times, labels) | `#939089` 5.5:1 | `#67625a` 5.7:1 | *new*; `--fg-faint` becomes decoration only |
| **alpenglow** (you) | `#f4a988` 9.2:1 | `#a8481e` 5.4:1 | `--accent` *and* `--mention` |
| **rain** (weather) | `#a2b0d8` 8.2:1 | `#4f5990` 6.2:1 | `--warn` |
| sage (sealed, reachable) | `#9ecba6` | `#376742` | `--ok` |
| red rock (failed) | `#f56b76` 6.1:1 | `#b3222e` 6.2:1 | `--danger` |
| glacier (links, threads) | `#a1cae8` | `#23588a` | *new* `--link` |

The night is slightly less saturated than today's indigo so the alpenglow can carry, and the
sidebar is the darkest surface (the near ridge in silhouette) with the message pane as sky.

**Why.** It gives the app a colour story nobody else tells (no chat app is warm-on-night with
rain-blue weather), fixes the amber collisions, and lifts every information-bearing text to 4.5:1+.
**Mockups:** `main-dark.png`, `main-light.png`, palette section of `styleguide.png` (ratios there
are computed live from `tokens.css`). **Impact H · Effort S.** Touches `app.css` only, plus a
handful of `--fg-faint` → `--fg-muted` swaps in `MessageLine`, `Sidebar`, `NickList`, `TopBar`.

### 2. Nick colours on one lightness

**What.** Twelve slots, same FNV-1a hash (`format.ts nickColorIndex`, TUI `format.rs nick_color`),
generated from one OKLCH ramp: L 0.80 / C 0.085 in dark, L 0.50 / C 0.105 in light. Hues are named
for the slope (glacier, sage, ochre, columbine, red rock, lichen, rain, dusk, fireweed, juniper,
sandstone, twilight). Each slot keeps its ANSI hue family where possible, so **huginn is orange in
both clients**; only slot 6 (light yellow) moves, to rain blue, because ANSI has two yellows.

**Why.** Every nick is equally legible (≥9:1 dark, ≥4.5:1 light incl. the sidebar) and none
shouts. **Mockup:** nick section of `styleguide.png`. **Impact M · Effort S.** `app.css`; TUI
`format.rs`.

### 3. A drawn icon set (icons.svg)

**What.** 22 icons on a 16 px grid, 1.5 px stroke, round caps, mitred peaks, `currentColor`,
replacing every emoji/Unicode glyph listed in the diagnosis. Two have rainshadow-specific meaning:

- **Weather icons** carry connection state: a **moon** when the servers answer, a **cloud** on a
  message that's waiting to go out (replaces `◷`/`⏳`), **rain** for a server out of reach.
- The **ridge** marks a *network* (sidebar headers, palette, dialogs). Channels stay typographic
  (`#` in mono); DMs get a nick-coloured initial instead of a dot, so nothing looks like a
  presence light the protocol can't back.

Channel settings use `tune` (sliders), not a gear; the member toggle uses `flock`.
**Mockup:** icons section of `styleguide.png`, in context in `main-*.png`. **Impact H · Effort M.**
New `Icon.svelte` (inline `<svg><use>` from a bundled sprite); `TopBar`, `Sidebar`,
`MessageLine`, `Composer`, `FileCard`, `NickList`, `ThreadPanel`, `OfflineBanner`,
`ReactionPicker`.

### 4. Typography: three voices

**What.** `--font-display: ui-serif` (New York in WKWebView) for the buffer title (18/600), network
names (14.5/600), the start-of-history line (16 italic), empty-state and dialog headlines (26/400)
and the wordmark (40/300, no more 0.5 em letterspacing). SF Pro for everything else at 13/1.5.
SF Mono at 11 px **only** for timestamps, closed-channel tags (`nest~n7edv4`), fingerprints,
message ids, commands, server URLs and sizes, with tabular numerals. Section labels go lowercase
(`channels`, `direct`), never all caps.

**Why.** A serif for *places* is the single most un-Slack thing a chat UI can do, and it fits the
literary corvid tone. Restricting mono to verifiable things teaches users what they can check.
**Mockup:** type section of `styleguide.png`; `main-*.png`. **Impact H · Effort S.** `app.css`,
`TopBar`, `Sidebar`, `MessageList` (origin marker), `Dialog`, `FirstRun`, `Unlock`.

### 5. The mark in the app: tile, ridge, horizon

**What.**
- **Tile** (`assets/rainshadow.svg`) only where the app introduces itself: first run, unlock,
  About, Dock, notifications. Never in working chrome.
- **Ridge** (`mark-ridge.svg`): the tile's skyline as one stroke, same vertices, with the lee moon.
  It draws the **start of every history** ("The beginning of #general", with who started it and
  whether it's open or closed), replacing `— start of #general —`, and heads empty states.
- **The horizon**: an 84 px strip at the foot of the sidebar, ridge silhouette with a moonlit rim.
  When every server answers there's a moon and "clear · 2 networks". When one doesn't, a cloud
  drifts over the windward slope and rains, the moon dims, the footer says "rain over corvidae",
  and the network header gets a small rain icon (`offline-dark.png`). This replaces the green
  `●` / red "offline" text in `Sidebar.svelte`.

**Why.** It puts the brand's actual meaning (shelter from the server's weather) where users look
for status. **Mockups:** `main-dark.png`, `offline-dark.png`, mark section of `styleguide.png`.
**Impact H · Effort M.** `Mountains.svelte` (gains `variant="tile|ridge"`), new `Horizon.svelte`,
`Sidebar`, `MessageList`, `FirstRun`, `Unlock`.

### 6. Shape, depth and the moonlit rim

**What.** 4 px spacing grid; radii 3 (kbd, tags) · 5 (chips, badges) · 7 (controls, rows) ·
11 (composer, popovers, cards) · 16 (dialogs). Badges become small rounded rectangles, not pills.
In dark, raised surfaces get `--rim`, a 1 px top highlight in moonlight, the same idea as the rim
on the mark's skyline; three elevations (`--elev-1` composer/chips, `--elev-2`
popovers/hover actions, `--shadow` dialogs). Light uses warm low shadows.

**Impact M · Effort S.** `app.css`, scattered component radii.

### 7. Motion: weather, not slot machines

**What.** `--ease-settle` and four durations (110 / 180 / 280 / 700 ms). New lines fade in with a
3 px rise; dialogs rise 6 px over a fading scrim; the weather banner lowers from the title bar. A
queued message's cloud **clears** over 700 ms when it's delivered, and the horizon's cloud drifts
off as the moon brightens when a server answers again. No spinners, no pulsing unread dots.
Everything goes instant under Reduce Motion (in `tokens.css`).

**Impact M · Effort M.** `MessageLine`, `OfflineBanner`, `Dialog`, `ThreadPanel`, `Horizon`.

### 8. Empty states that teach the model

**What.** Every empty view gets the ridge, one serif line and one or two sentences about *where
things live and who can read them*, then one next step:

- Empty channel: "**Quiet up here.** Nothing has been said in #roost yet. Whatever you write is
  sealed for its 3 members on this Mac, before it leaves for the server." (`empty-light.png`)
- No search hits: "Nothing on this Mac matches '409 storm'. Search runs here, over your own
  history. The server can't read your messages, so it can't search them either."
- No DMs, and offline ("Waiting out the weather."): see the empty-states section of
  `styleguide.png`.

**Impact M · Effort S.** `MessageList`, search dialog, `Sidebar`.

### Weather banner (with the offline work)

The offline banner moves from amber to rain, with a rain icon, the server in mono, and gentler
words: "corvidae is out of reach · trying again in 8 s · 2 messages waiting to go out", "Try now"
(`offline-dark.png`). Permanent failures stay red rock with "Send again" / "Discard".

## TUI follow-through

Carries over:
- **Nick ramp.** Emit the same 12 hex values as truecolor when `COLORTERM=truecolor`, falling back to
  the nearest xterm-256 entry; slot order is already shared.
- **Semantic roles.** Alpenglow (xterm 216) for highlights, mentions and the new-messages line;
  rain (xterm 146) for offline/queued and the status buffer (instead of 105 violet); sage for ok;
  red rock (204) only for failures. That cuts the TUI's own yellow/orange collisions too.
- **Glyph meaning.** Use `☁` for a queued line where the font supports it (`⏳` today), and
  "rain over corvidae" wording in the status bar.
- **The ridge.** The braille banner already exists; draw a one-line ridge (`▁▂▄▂▆█▅▃▄▂▁` style)
  as the start-of-history marker.

Doesn't carry: the serif, the icon set, elevation and motion. The terminal's own font is the
TUI's identity, and drawn icons in a terminal would fight it.

## Risks and open questions

1. **New York availability.** `ui-serif` resolves to New York in WKWebView on macOS 13+, which is
   the only shipping target; the stack falls back to Iowan Old Style/Palatino. If a Linux/Windows
   build ever happens, the serif is the first thing that changes. *Owner: are you OK with a serif
   in the title bar? It's the boldest call here.*
2. **Mentions share the accent.** The focus ring, primary buttons and mentions are all alpenglow,
   on purpose ("it's about you"). If that proves too busy, mentions could get alpenglow only as a
   left rule and tint, which is what the mockups already do.
3. **Rain as warning.** Offline is deliberately not alarming. If testers miss it, the fallback is
   to tint the banner more, not to change hue.
4. **Slot 6 changes family** (light yellow → rain blue) between TUI ANSI and this ramp until the
   TUI adopts truecolor. Minor; noted.
5. **The horizon costs 84 px** of sidebar. With many channels it can collapse to a 32 px footer
   with only the moon/cloud icon.
6. **Fingerprints in the member list** (shown in the mockup) are a trust-lens feature; I only
   styled them. Coordinate with that proposal.

## Files

- `tokens.css`: design tokens, drop-in for `app.css` (dark + light, mapped to current names)
- `icons.svg`: icon sprite · `mark-ridge.svg`: the in-app ridge mark
- `contrast.cjs`: WCAG check of every promised pair (`node contrast.cjs`), and the OKLCH ramp
  generator (`node contrast.cjs nicks`)
- `mockup-main.html` (`?theme=light`, `?state=offline|empty`), `mockup-styleguide.html`
- `render.cjs`: inlines tokens, icons and the mark into the mockups, renders the PNGs in WebKit
- PNGs: `main-dark.png`, `main-light.png`, `offline-dark.png`, `empty-light.png`,
  `styleguide-top.png`, `styleguide.png` (full page)

![Main view, light](main-light.png)
![Offline: rain over corvidae](offline-dark.png)
![Empty channel, light](empty-light.png)
![Style sheet](styleguide.png)
