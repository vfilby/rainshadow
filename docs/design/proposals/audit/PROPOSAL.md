# Audit: usability and accessibility, plus the first-run and invite/join flows

**Slug:** `audit` · **Lens:** reality check. What breaks today, what ships this week, what needs a redesign.

## Thesis

rainshadow's GUI is better built than most young apps: real `<form>`s, labelled icon buttons, a live
region for new messages, a dialog focus trap, honest failed and queued states, and every action also a
`/command`. But it was built and tested with a mouse at 100% zoom, and it shows. A keyboard user can
type into the room behind an open sheet, can't get out of the composer with Tab, and can't reach Reply
or React. At 200% zoom the conversation collapses to one letter per line. A third of the text tokens fail
contrast. The two flows that decide whether anyone stays, **getting in** and **letting someone in**, make
people do the protocol's thinking for it. My direction: fix the floor first (about a week of small, local
changes), then rebuild first run and invite/join around one idea. **A link is the whole onboarding**: paste
it, check one code out loud, wait in a place that explains the wait. None of this needs server or protocol
changes.

## How I audited

- Ran the real UI on the mock backend (`npx vite --port 1533`, with `?empty`, `?locked`, `?encrypted`,
  `?offline`) and drove it with Playwright: [`tools/walk.cjs`](tools/walk.cjs) walks every flow in the
  brief (first run → create → invite; join → waiting; unlock; reactions; threads; closed channel; attach;
  offline/queued; settings; search; palette) and records tab order, focus visibility, hit targets,
  accessible names, `prefers-reduced-motion` and reflow into `shots/walk.json`.
  [`tools/probe.cjs`](tools/probe.cjs) runs targeted checks (where focus is, what typing does).
  The run screenshots cited here are in [`shots/`](shots/) (re-run `tools/walk.cjs` for the full set of 30).
- Contrast measured straight from `app.css` tokens, with translucent tokens composited:
  [`tools/contrast.cjs`](tools/contrast.cjs) → [`contrast.md`](contrast.md). **8 of 36 pairs fail in
  dark, 14 in light.**
- Heuristics: Nielsen's 10 and WCAG 2.2 AA. Evidence plates are in
  [`annotated.html`](annotated.html), rendered as `annotated-*.png`.

![](annotated-1-invite-focus.png)

## Findings, ranked

Severity: **Critical** blocks a task for some users or risks a wrong send. **Major** is a WCAG AA fail or a
real slowdown. **Minor** is friction. Effort: S < 1 day, M a few days, L a redesign.

| # | Sev | Finding (evidence) | Component | Fix | Eff |
|---|---|---|---|---|---|
| A1 | Crit | **Sheets with async content never take focus.** ⌘I: typing "oops" went into #general's composer behind the modal. Tab never enters the sheet (plate 1). WCAG 2.4.3 / 2.1.2 | `Dialog.svelte`, `InviteDialog.svelte` | Focus the sheet (`tabindex=-1`) synchronously, then the first field when it appears. Set `inert` on `.window` while a sheet is open. Move the trap to the sheet. | S |
| A2 | Crit | **Composer traps Tab.** Tab/⇧Tab always run nick completion, even in an empty composer. Keyboard focus can't leave (2.1.2) | `Composer.svelte` `onkeydown` | Complete only when the caret follows a word character; otherwise let Tab move focus. Add F6 / ⌘⌥←→ to cycle sidebar, messages and composer. | S |
| A3 | Crit | **Reflow at 200%.** The centre column shrinks to 180px and text wraps one letter per line. The top bar overprints itself (plate 2). 1.4.10 / 1.4.4 | `App.svelte`, `MessageLine.svelte`, `TopBar.svelte` | Breakpoints: hide the member list below ~900px, make the sidebar an overlay below ~700px, put the nick above the text in narrow columns. Mockup: `mockup-quickwins-3-zoom200.png` | M |
| A4 | Crit | **Message actions are hover-only.** `.actions{display:none}` until `:hover`/`:focus-within`, and lines aren't focusable, so reply, react, edit and mark-unread can't be reached by keyboard or VoiceOver (plate 4). 2.1.1 | `MessageList.svelte`, `MessageLine.svelte` | Make the log one tab stop with a roving `tabindex` over lines: ↑↓ move, R reply, E react, Esc back to the composer. Show the bar on focus with text labels. | M |
| F1 | Crit | **Joining from first run lands in the status buffer.** The waiting explanation is skipped. All a new user gets is a 200px dashed card and "MLS + X-Wing" (plate 3) | `App.svelte` (`firstRun`), `JoinNetworkForm.svelte` | Keep first run on screen until `network_joined`, as a full waiting room (mockup below). | S |
| A5 | Maj | **The offline countdown is in a live region.** "retrying in 8s… 7s…" re-announces every second (plate 6). 4.1.3 | `OfflineBanner.svelte` | Take the countdown out of `aria-live`. Announce only offline, back online and queued count. | S |
| C1 | Maj | **`--fg-faint` fails everywhere.** 3.0–3.7:1 dark, 2.4–3.3:1 light, used for timestamps, section labels, placeholders and "or type /cmd". Light also fails on `--fg-dim` on the active row (3.9), the mention badge (3.76) and 4 nick colours (4.05–4.46). 1.4.3 | `app.css` | Dark `--fg-faint #8e8fa6`, `--fg-dim #b3b0c0`. Light `--fg-faint #5c5d72`, `--fg-dim #4f5266`, white on the mention badge, `--nick-0 #0d7380`, `-5 #357a2e`, `-6 #806600`, `-9 #117580` (all measured ≥ 4.5) | S |
| C2 | Maj | **Input and chip borders are 1.5–1.9:1.** The composer, fields and reaction chips barely have edges. 1.4.11 | `app.css` | New `--border-input` (dark `#646f9c` 3.4:1, light `#8a805f` 3.7:1) for inputs and chips only; keep the soft dividers. | S |
| U1 | Maj | **The green dot on DMs reads as "online".** rainshadow has no presence by design, so the UI promises what the protocol refuses to know. | `Sidebar.svelte` `.glyph.at` | Use `@` or no glyph. Never green. | S |
| U2 | Maj | **Opening Invite mints a link.** Every ⌘I makes a new single-use invite, and the list shows only hex IDs and dates. | `InviteDialog.svelte` | Mint on an explicit "Create invite link". Add a local "for whom" note. Mockup below. | S/M |
| F2 | Maj | **The create form is 936px tall** in an 800px window, so the submit button is below the fold. It shows everyone a server CLI command. A pasted invite link gets an error instead of a switch (plate 5). | `CreateNetworkForm.svelte`, `FirstRun.svelte` | One smart link field (both kinds self-identify). Server help goes behind "I run a server". Errors use `aria-describedby`/`aria-invalid` and focus the field. | S |
| A6 | Maj | **Reduced motion is ignored except for one dot.** The sheet's overshoot drop, spinners, toast rise, `scrollIntoView({behavior:"smooth"})` on reply jump, and the flash all still run. | `Dialog`, `Sidebar`, `JoinNetworkForm`, `Toasts`, `MessageList` | One global `@media (prefers-reduced-motion: reduce)` block in `app.css`, and `behavior: "auto"` when it matches. | S |
| A7 | Maj | **Composer and palette autocomplete aren't comboboxes.** The composer `textarea` has no `role`, `aria-expanded`, `aria-controls` or `aria-activedescendant`. The palette has activedescendant but no `role="combobox"`. 4.1.2 | `Composer.svelte`, `QuickSwitcher.svelte` | Add the ARIA 1.2 combobox attributes; the options already have ids or can get them. | S |
| A8 | Min | **Mentions are colour-only**; screen readers get nothing. | `MessageLine.svelte` | Add an "@ you" text pill, or at least sr-only "mentions you". | S |
| A9 | Min | **Reaction chip names are "🪶1".** Who reacted is only in `title`. | `MessageLine.svelte` | `aria-label="🪶 2: you, lenore"`, or show the nicks in the chip. | S |
| A10 | Min | **Headings spelled with spaces.** `<h1>r a i n s h a d o w</h1>` is read letter by letter. | `FirstRun.svelte`, `MessageList.svelte` | Real word plus `letter-spacing`. | S |
| A11 | Min | **Small targets.** Thread link 20px, 📎 22×20, file Save 17px high; settings checkboxes 13px (their labels make up for it). 2.5.8 | `MessageLine`, `Composer`, `FileCard` | Minimum 24px height. | S |
| A12 | Min | **The reaction picker doesn't return focus** to ☺ on close, and has no arrow-key navigation. | `ReactionPicker.svelte` | Restore focus to the trigger; make it a radiogroup or toolbar with arrows. | S |
| U3 | Min | **Cryptic actions.** ◔ (mark unread) and `#e917b0` (copy id) sit in the main toolbar; ＋ in the top bar means "invite to channel" while + in the sidebar means "new channel"; ✉ means "invite to network". | `MessageLine`, `TopBar` | Text labels for the ambiguous ones, msgid under "More…", one "Invite…" menu (channel / network). | S |
| U4 | Min | **"Queued" is 55% opacity plus a 10px ◷.** Offline shows three times: banner, red dots, footer. | `MessageLine`, `Sidebar` | A "queued" text tag, and drop the footer duplicate. | S |
| U5 | Min | **Vocabulary drifts.** Settings say "queries", the sidebar says "Direct messages"; "drop", "slot" and "flock" appear in user-facing copy. | copy | One glossary: keep IRC words where users type them (`/query`) and plain words in UI labels. | S |

Not problems (keep them): the first-run explainer *is* honest; the failed-send row with Retry/Discard; the
invite-link paste guard in the composer; notification privacy levels; ⌘K with `/ # @` narrowing; and the
closed-channel dialog, which explains tags well (`shots/26-new-closed-channel.png`).

## Principles

1. **Keyboard parity is a feature of an IRC client, not compliance.** If weechat can do it with keys, so
   can the GUI, and Tab completion must never cost focus.
2. **Say the wait out loud.** Admission depends on another person's app being open. Every waiting state
   names who it's waiting on and what happens next.
3. **One code, compared by voice.** The fingerprint is the only trust ceremony. Show it big, grouped,
   unbreakable, on both sides, with the instruction to read it aloud.
4. **Never imply what the server can't know.** No presence dots, no read ticks, no "delivered".
5. **Quiet, not faint.** Calm comes from hierarchy and space, not from 3:1 grey.

## Proposals

### P1 · This week's floor (quick wins). Impact H, effort S–M
A1, A2, A5–A12, C1, C2, U1, U3, U4 above: roughly 15 local changes, none touching the bridge. The result,
in the current layout: [`mockup-quickwins.html`](mockup-quickwins.html).
Touches `app.css`, `Dialog`, `Composer`, `MessageList`, `MessageLine`, `OfflineBanner`, `Sidebar`,
`TopBar`, `ReactionPicker`, `QuickSwitcher`, `FirstRun`.

![](mockup-quickwins-1-dark.png)

### P2 · Responsive shell for zoom and small windows (A3). Impact H, effort M
Container breakpoints rather than viewport ones, so the thread panel counts. The member list goes first, then
the sidebar becomes an overlay (☰ or ⌘K), then the nick moves above the text. Nothing is removed: every panel
is still one shortcut away. Touches `App.svelte`, `TopBar`, `MessageLine`.

![](mockup-quickwins-3-zoom200.png)

### P3 · First run is one paste field. Impact H, effort M
[`mockup-first-run.html`](mockup-first-run.html). The left column shows the journey (paste → check → they
let you in) so the hardest fact, that someone has to admit you, is visible before you start. The right
column holds one task. Links self-identify (`/join?` vs `/create?`, `format.ts` already parses both), so
there's one field, not two doors. Server-owner help and "no link yet?" move into disclosures. Step 2 shows
the inviter's fingerprint large with "read it out loud", and the nick with a live preview line. Step 3 is
a real waiting room: a timeline (request left → inviter's rainshadow admits you → you're in), elapsed time
at minute granularity (not a live-region ticker), Cancel, "Wait in the background", and one useful thing to
do meanwhile (set a passcode, which also surfaces encryption at rest). Touches `FirstRun`,
`JoinNetworkForm`, `CreateNetworkForm`, `App.svelte` (stay on first run while `pending` is non-empty).

![](mockup-first-run-2-link-read.png)
![](mockup-first-run-3-waiting.png)

### P4 · Invite is a three-step sheet. Impact H, effort M
[`mockup-invite.html`](mockup-invite.html). (1) **Who is it for?** A local note, kept in the GUI settings
file keyed by invite id and never sent anywhere, plus three plain facts: works once, whoever holds it can ask,
your app admits them. (2) **Send and confirm**: Copy, with the clipboard-hiding note, beside "read them
your fingerprint", in two panels so the link and the code obviously travel separately. (3) **Invites**:
notes, made-at, used / not used, Revoke, matching `/network invites`. A link is minted only on "Create
invite link". Touches `InviteDialog`, `Dialogs`, settings (`invite_notes`), `TopBar`/`Sidebar` entry points.

![](mockup-invite-2-send.png)

## TUI follow-through

- **Carries over:** the same copy and journey for `/network join` and `/network invite` (the waiting text,
  "read it out loud", fingerprints that never wrap mid-group); local invite notes (`/network invite
  [note]`, shown by `/network invites`); queued shown as a word, not just a dim line; no presence glyph on
  queries; the corrected light nick colours for 256-colour light terminals.
- **Doesn't:** roving focus, comboboxes, reflow and reduced motion are GUI concerns. The TUI is already
  keyboard-native, so the GUI should borrow from it (↑↓ over lines, single-key actions).

## Risks and open questions

1. **Tab semantics.** Weechat users expect Tab to always complete. My rule (complete only after a word
   character) keeps that for every real use. Is an empty-composer Tab moving focus acceptable to the owner?
2. **Invite notes are local and unverifiable.** "lenore" is what *you* wrote, not who used the link. The
   invites list can only say "someone was admitted", because `InviteDto` doesn't link an invite to a
   member. Do we want core to report which member consumed which invite (local-only, no server cost)?
3. **The mock shows a different inviter fingerprint** before and after submitting a join. Probably a mock
   artefact (`fp()` is random), but verify on the real backend: if it's real, the whole trust ceremony is broken.
4. **Contrast vs calm.** Raising `--fg-faint` flattens the dim/faint hierarchy. The fix leans on size and
   weight instead; the calm/identity designers should check it against their palettes.
5. Not covered: VoiceOver on the real WKWebView (all checks ran in Chromium), and Touch ID unlock.

## Files

- `PROPOSAL.md`, `contrast.md`
- `annotated.html` → `annotated-1…6-*.png` (evidence plates)
- `mockup-first-run.html` → `mockup-first-run-1…4-*.png` (welcome, link read, waiting, welcome light)
- `mockup-invite.html` → `mockup-invite-1…3-*.png` (who, send and confirm, invites list)
- `mockup-quickwins.html` → `mockup-quickwins-1…3-*.png` (dark, light, 200% zoom)
- `render.cjs` (renders all of the above), `tools/walk.cjs`, `tools/probe.cjs`, `tools/contrast.cjs`,
  `shots/` (raw run screenshots + `walk.json`)
