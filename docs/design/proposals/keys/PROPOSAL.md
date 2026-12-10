# keys: one command line, numbered buffers, the same hands in both clients

## Thesis

rainshadow should stop apologising for its IRC heritage and use it as the thing that sets it apart from
Slack. Slack is a building you walk around with a mouse. rainshadow can be an instrument you play: every
buffer has a **number**, attention lives in one **hotlist**, every action is a **command** you can see
before you run it, and the Mac app and the terminal share **one keymap**. The trick for people who
don't know IRC is to make the command line *teach itself*. Every click repeats its slash form, every
command shows a live preview of what will happen (and what the server will learn), and anything
reversible gets ⌘Z. Mouse users lose nothing. Keyboard users never have to reach for it.

![main view, dark](main-dark.png)

## Diagnosis (from the keyboard)

1. **The numbers are there but you can't see them.** ⌘1..9 already follows sidebar order (`App.svelte`
   `onkeydown`), but `Sidebar.svelte` doesn't show any numbers (baseline `dark-general.png`), so the
   shortcut only works if you count rows yourself. The TUI shows ` 1. status`, the GUI shows nothing,
   and the two disagree on status (TUI buffer 1, GUI ⌘0).
2. **No hotlist.** The TUI status bar has weechat's `[Act: 3:shallows(1) 5:blackberry(1@)]` (`ui.rs`
   `hotlist`). The GUI only has sidebar badges, so to find "what needs me" you have to scan the list.
3. **The keymaps contradict each other.** ⌥↑/⌥↓ means *next unread* in the GUI and *select a line*
   in the TUI. ↑ in an empty composer edits your last message in the GUI (a Slack habit, despite
   GUI.md calling it IRC) and walks history in the TUI. Someone who uses both will trip over this every day.
4. **Line actions need the mouse.** Reply, react, edit and copy-msgid only appear on hover
   (`MessageLine.svelte`, baseline `light-thread.png`). The TUI can select lines from the keyboard; the
   GUI can't. Msgids, which every `/reply` `/edit` `/react` needs, are hidden unless you hover.
5. **The palette tells you what a command is called, not what it will do.**
   The baseline `dark-palette-commands.png` lists `/network kick <nick> [reason]` next to
   `/network list` with the same visual weight. Choosing either drops raw text into the composer. The
   composer's `/` autocomplete (`Composer.svelte`, `ac`) only matches names, and usage errors show up
   after ↩, not while you type. For someone new to IRC that is a blank prompt with risky words in it.
6. **The top bar uses unlabeled glyphs** (⌕ + ⚙ ✉ 👥, GUI.md §10 says as much). None of them shows
   its key.

## Principles

1. **Everything has a name you can type.** Every button, menu item and dialog is a command. The UI
   says which one, every time.
2. **Show it before it happens.** Commands preview their effect as you type: who sees what, what the
   server learns, and whether it can be undone.
3. **Numbers and the hotlist come first.** Navigation goes by buffer number and by activity, not by
   scanning a list.
4. **One keymap, two clients.** A key means the same thing in the Mac app and the terminal, or it's
   free in one of them.
5. **The mouse is welcome but never required.** Anything you can hover, you can also select from the keyboard.

## Proposals

### 1. Numbered buffer list, status = 0 everywhere
**What.** A dim monospace number in front of every sidebar row: networks too, group and DM dividers
not. Status is `0` in both clients. Networks keep their own numbered row. Closed channels show their
tag dimmed (`offshore~n7edv4`) the way the TUI does, instead of a lock emoji. The sidebar footer lists
the three keys worth learning first (⌘1–9, ⌥A, ⌘/). Buffers past 9: open ⌘K and type `12 ↩`.
**Why.** The binding already exists; this makes it visible, and it's the same mental model as
`/buffer 12` and the TUI's list. **Mockup** `main-dark.png`, `main-light.png`.
**Impact** H · **Effort** S · **Touches** `Sidebar.svelte`, `App.svelte` (⌘0/⌘1–9 already there),
`palette.ts` (numeric query → buffer), TUI `ui.rs::draw_buflist` (renumber from 0).

### 2. A status line with the hotlist
**What.** A 28px monospace line between the messages and the composer, laid out like the TUI's status
bar: time · `@tahlequah on jpod` · `2:#general` · `5 users ⌘⇧L` · connectivity · `act 5 blackberry @1 ·
4 shallows 1 · 8 watch 1 ⌥A`. Mentions come first in amber, then by number. The chips are clickable.
**⌥A** (weechat's Alt-A) jumps to the hottest buffer. Pending/failed counts show here too, as the TUI's
`[1 not sent: /retry]` does. The labelled member toggle replaces the 👥 glyph.
**Why.** One place answers "what needs me", in the same words in both clients, without adding a
badge to every row. It shows only local state (unread counts, my own connectivity), so there is no
presence and nothing new for the server. **Mockup** every screenshot.
**Impact** H · **Effort** S · **Touches** new `StatusLine.svelte`, `TopBar.svelte` (loses the glyph
buttons), `App.svelte` (⌥A), state `app.svelte.ts` (hotlist order: port `ui.rs::hotlist`).

### 3. Select mode for lines (⌥↑/⌥↓)
**What.** ⌥↑ selects the newest line. ↑/↓ move, and the composer turns into a mode line:
`SELECT blackberry 18:45 a41c07 · r reply · t thread · + react · y copy id · e edit · u unread · esc`.
Keys that don't apply are dimmed (edit on someone else's line). `r` opens the thread pane with the
composer focused, so the msgid is bound for you and nobody types hex. Hover actions stay for mouse users.
**Why.** This fixes the ⌥↑ conflict in the TUI's favour (it already does this) and makes every line
action reachable from the keyboard. Next-unread moves to ⌥A. **Mockup** `main-dark.png` (bottom).
**Impact** H · **Effort** M · **Touches** `MessageList.svelte`, `MessageLine.svelte`,
`Composer.svelte` (mode line), `App.svelte`. TUI: add the same single-letter keys to its existing selection.

### 4. Command receipt: a live preview while you compose
**What.** When the composer holds a slash command, a card above it shows the parsed command as you
type. Each argument is a pill (filled ✓, current one outlined, missing ones listed), with a
**ready** state, and five plain rows:
*what happens* · *who sees what* (the exact notice line) · *the person affected* · *what the server
sees* · *undo*. It can also offer a fix-up action ("#general is open, so they can /join again:
⌥M make it invite-only first"). ⇥ moves to the next argument and completes nicks, `#chan` and
msgids. ⌥↑ picks a msgid from the lines above.
**Why.** This is how /commands become safe for people who have never used IRC, and it is honest
security UI (GUI.md §2.5): "what the server sees" is rainshadow's whole point, so put it where the
decision gets made. The text comes from SPEC §7.4/§8/§13. The parse is already a bridge call
(`parse_command`). **Mockup** `compose-dark.png`, `compose-light.png`.
**Impact** H · **Effort** M (catalog text) to L (all 41 commands) · **Touches** `Composer.svelte`,
new `CommandReceipt.svelte`; `rainshadow-commands` catalog gains `effect`, `seen_by`, `server_sees`
and `undo` fields so the TUI can print the same text (`/help kick`, or a dim preview line).

### 5. Palette with a preview pane, shortcuts and recents
**What.** ⌘K gets wider and splits: results on the left, details for the highlighted item on the
right (signature pills, two worked examples using real nicks in this buffer, who can run it, what
the recipient sees, what the server sees, undo, terminal equivalent). Each row shows its key if it
has one (`⌘I`, `⌥M`). A "you ran recently" section lets you repeat a command, and a one-time tip
explains numbers and scopes. ↩ moves a command into the composer, where the receipt (4) takes over.
⇥ does the same and also completes the first argument. Digits jump to a buffer.
**Why.** The palette is where people go to find commands, so it should explain them. Showing shortcuts
in results is how people learn them without reading a manual. **Mockup** `palette-dark.png`.
**Impact** M · **Effort** M · **Touches** the palette dialog in `dialogs/`, `palette.ts` (numeric
target, recents, key hints), `palette.catalog.json` (fields from 4).

### 6. Every click repeats its command, and ⌘Z undoes it
**What.** After any GUI action that has a slash form, a small toast says what happened, the command
it's equivalent to, and offers **⌘Z** if it can be reversed: "✓ Filed #shallows under projects · same as
typing `/group projects` · ⌘Z undo". Undo means running the inverse command (group → previous
group, topic → old topic, mode, rename, react toggle, part of an *open* channel → rejoin,
close DM → reopen). Kicks, network leave, part of a *closed* channel and sent messages **can't** be
undone (end-to-end encrypted and already delivered). For those the receipt says so up front instead of
offering a fake undo. `/undo` in the TUI.
**Why.** People learn the commands by watching the app use them, and they're more willing to try things
when there is a way back. **Mockup** `main-dark.png` (toast).
**Impact** M · **Effort** M · **Touches** `Toasts.svelte`, `dispatch.ts` (record the inverse
`Command`), dialogs (emit their command). Client-only: no core change.

### 7. Split panes; a thread is a pane
**What.** ⌘\ splits the view and shows any buffer next to the current one (`/split 5`). ⌘⌥←/→ moves
focus. There is one composer, and its prompt names the target: `[tahlequah → 2:#general]`. The thread panel becomes one more pane
type, so the same keys move between buffer, thread and buffer. Panes hide the nicklist
(⌘⇧L brings it back). Nick completion shows its options above the composer: at the start of a line,
the most recent speakers first, ⇥ to cycle, ⇧⇥ back, and it adds `nick: ` the way IRC does.
**Why.** Following a channel and a DM, or two networks, is the IRC power move. Slack doesn't have it,
and it matters more when there are few people and several networks. **Mockup** `split-light.png`.
**Impact** M · **Effort** L · **Touches** `App.svelte` layout, `MessageList.svelte` (multi-instance),
`ThreadPanel.svelte` → generic pane, `Composer.svelte` (target, completion strip), `NickList.svelte`.

### 8. One keymap, published (⌘/)
**What.** A keys sheet with Mac | terminal | command columns, and the changes marked. The final
mapping: ⌘K/Ctrl-K jump or run · ⌘0–9/Alt-0–9 buffers · ⌘[ ]/Alt-←→ prev/next · **⌥A/Alt-A**
next activity · **⌥⇥/Alt-<** back · **⌥↑↓/Alt-↑↓** select · ⇥ complete · ↑↓ history ·
⌘\/Alt-\ split · ⌘⌥←→/F4 pane · ⌘⇧L/F3 members · ⌘⇧M/F2 msgids · ⌘F/Ctrl-R find · ⌘Z/Alt-Z undo · Esc.
New client commands: `/next`, `/back`, `/split`, `/unsplit`, `/undo` (client-side, in
`rainshadow-commands`). **Mockup** `keys-dark.png`.
**Impact** M · **Effort** S · **Touches** new `KeysSheet.svelte`, the native menu (bridge, owner
process), TUI `help.rs::KEYS` and `app.rs` key handling.

## TUI follow-through

**Carries over directly:** numbering from 0 (status), Alt-A / Alt-< / Alt-Z, `/next` `/back` `/undo`
`/split`, single-letter keys in its existing line selection (r t + e y u), the most-recent-speaker
nick order, and receipt text: when the input starts with `/`, a dim line above the input shows the
signature with the current argument and the "server sees / undo" summary from the shared catalog.
The command echo is native to the TUI already (the command *is* the action). It should print
"⌘Z-able" changes with their inverse, e.g. `-- grouped #shallows (undo: /undo)`.

**Shouldn't carry over:** the full receipt card (too tall for an 80×24 terminal; a single line plus
`/help <cmd>` is enough), the palette preview pane (the TUI palette stays one column), clickable hotlist chips
(the TUI already handles clicks), and toasts (use the status buffer).

## Risks and open questions

- **⌥ on non-US keyboards.** ⌥A, ⌥M and ⌥↑ also type characters (å, µ), and Swedish or Norwegian
  users really do type å. Option one: match `event.code` and let ⌥-letters type when the composer has
  text. Option two: ⌃-chords on the Mac. The owner needs to pick one.
- **Changing ⌥↑ and ↑ in the GUI** breaks muscle memory for current users (probably just the owner). I
  think it's worth it for one model, but it is a breaking change.
- **Receipt copy has to stay true.** "What the server sees" is a security claim. The text should
  live in the catalog next to the code, be reviewed against SPEC §13, and get tests that snapshot it.
  If we can't keep it accurate, drop that row rather than reassure people falsely.
- **Undo semantics on shared state.** Undoing a topic change that someone else has since overwritten
  should refuse ("blackberry changed it since"), not clobber it. Undo history is per session and local only.
- **Split panes in the GUI** are the largest piece and the least proven. Ship 1–6 first, then see
  whether people actually run two buffers at once.
- **Density for newcomers.** A status line, numbers and keycaps can look like a cockpit. The footer hints
  and the palette tip should disappear after the first week (a client setting, never telemetry).
