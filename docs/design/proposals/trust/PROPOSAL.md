# Trust, made legible

*Designer slug: `trust`. Lens: privacy and trust you can see.*

## Thesis

rainshadow's protocol already makes precise promises: who can read a channel, from which moment, what
an ex-member keeps, what the rest of the network can infer, and what the server stores. The GUI shows
almost none of this. It shows a padlock on one channel, an `@`, and a fingerprint tucked into a popover.
My direction: **stop decorating security and start stating audiences.** Every place where you write or
read, the app says *who* can read it, *since when*, and *who else learns anything*. It says this in
names and plain sentences, never in ciphers. Membership changes become visible boundaries in the log.
States are honest: queued, in the drop, failed, and "rainshadow can't know" where Slack-likes would fake
a read receipt. The app never needs to say "encrypted", because everything is. It marks the exceptions
and the consequences, and it does that in the same words in the TUI.

![channel view, dark](channel-dark.png)

## Diagnosis (current GUI, from this lens)

1. **Who can read this is never on screen.** `dark-general.png` shows a member list (`NickList.svelte`)
   labelled "5 MEMBERS". It doesn't say that membership is the audience, that new members won't get
   history, or that open-channel membership is public to the whole network.
2. **The padlock means something it doesn't look like.** `offshore~n7edv4` in the sidebar has a 🔒
   (`Sidebar.svelte`). GUI.md §3 itself has to explain that it means "not listed", not "more encrypted".
   Next to it, `#general` looks unlocked, which suggests it's less protected. It isn't.
3. **Membership changes are near-silent.** GUI.md §10 lists "others leaving a network or channel
   without a kick are silent apart from the member list". Joins are `-->` notices in the same grey as
   topic changes. The most security-relevant event in a group chat, the audience changing, carries the
   same weight as a topic edit.
4. **A green dot implies presence.** In `dark-general.png` the query `blackberry` has a green `●`
   (`Sidebar.svelte:64`), and the sidebar footer uses the same green `●` for "server reachable". A
   reader will take it as "blackberry is online". The protocol has no presence and must never imply it.
5. **Message state is one glyph.** Queued shows `◷` with a tooltip (`MessageLine.svelte:101`); sent
   shows nothing. Fine for density, but nobody can learn what "sent" means here (sealed, sitting in a
   dead drop for 14 days) or why there's no "read".
6. **The invite sheet hides its own model.** `dark-invite.png` leads with a giant "Copy invite link"
   button and a raw link. The fingerprint is shown, but comparing it is optional and invisible: nothing
   asks you to do it, nothing remembers that you did, and the joiner's side (`JoinNetworkForm.svelte`)
   stops caring once admitted.
7. **Channel settings only talk about management.** `ChannelSettingsDialog.svelte` shows a closed
   channel as one line ("Closed 🔒 · not listed…") and "can't be renamed yet". The tag, the most
   important fact for spotting a look-alike, isn't explained anywhere.
8. **File expiry is invisible.** `FileCard.svelte` shows name, size, Save. The server drops chunks
   after the TTL (SPEC §6.4, §8.8), and the first anyone hears of it is "no longer on the server".
9. **"What the server sees" exists only in SPEC §13 and Dev mode.** It's the product's pitch and its
   most honest section, and only developers can see it.

## Principles

1. **Mark exceptions, not the norm.** Everything is E2EE, so no padlocks, shields or "secure" badges.
   UI weight goes to what's unusual: queued, failed, not compared, changed audience, expiring.
2. **Say who, not how.** "Sealed for blackberry, ruffles, granny and you" beats "MLS epoch 41". Names, counts,
   times. Crypto words only in Dev mode.
3. **Show consequences at the moment of action.** Before you add someone, say what they will and
   won't see, and who notices. After, leave a boundary in the log.
4. **Never claim what we can't know.** No presence, no delivered-to-person, no read receipts. Where
   another app would show a tick, say "rainshadow can't know" once, kindly, and move on.
5. **Disclose the leaks too.** The server can link the devices polling the same mailboxes; other
   network members see that *an* invitation happened. Saying so is what makes the rest believable.
6. **One vocabulary for both clients.** *listed / invite-only / closed*, *queued / in the drop*,
   *compared*, *can read from here on*. Same words in TUI notices, GUI copy and SPEC.

## Proposals

### P1. Audience line above the composer
**What:** One quiet line above the input: "Sealed for **blackberry**, **ruffles**, **granny** and you", and on
the right, the one fact that matters for this kind of channel ("nobody else on jpod knows #offshore
exists"; for an open channel, "anyone on jpod can join and read from then on"; for a query, "only
blackberry"). Over about 6 people it becomes "Sealed for 23 people · who?". It updates live when
membership changes, so you never type into a room whose audience just changed without seeing it.
**Why:** It's the envelope's address line. It answers "who will read this" where the question comes up.
**Mockup:** `channel-dark.png`, `channel-light.png` (bottom). **Impact H · Effort S.**
**Touches:** `Composer.svelte` (uses `names` and `members_changed`, already on the bridge).

### P2. Membership seams in the timeline
**What:** Adds, joins, leaves and removals render as a **seam**, a full-width boundary rather than a
grey notice: `+ granny  blackberry added granny. 5 can read from here on.` with a second line spelling out the
consequence ("granny sees what's said after this line. The 38 messages above stay with the people who
were here for them." / "Nothing after this line reaches scarlet. What scarlet saw before stays on
scarlet's device; rainshadow can't take it back."). A closed channel opens with an **origin card** that
explains its kind and tag once. For a removal, the seam says "removing scarlet…" until the cascade
commit lands (SPEC §14 "Window"), then settles. That's the honest state for those ≥10 s.
**Why:** The audience changing is the single most important security event in a group. Today it's
silent for leaves (GUI.md §10).
**Mockup:** `channel-dark.png`. **Impact H · Effort M** (core needs to emit channel member-change events
with actor and reason; today only the member list updates).
**Touches:** `MessageList.svelte`, `MessageLine.svelte` (new `seam` line kind), core `Event`, `ChatLineDto`.

### P3. Honest message states, explained once
**What:** Three states, no ticks: `◷ queued on this Mac` (warm, dimmed line), **in the drop** (shown
only on hover or for your latest message), and `failed` with Retry/Discard as today. Hovering or
focusing your own line opens a small "path" popover: *Sealed* for {names} at hh:mm:ss → *In the drop*
on {server}, held 14 days → *Read?* "rainshadow can't know. The server is never told who fetched it."
**Why:** It teaches the dead-drop model in a place people actually look, and preempts "why no read
receipts?" forever. "In the drop" is already the app's own phrase (`JoinNetworkForm`).
**Mockup:** `channel-dark.png` (popover over 18:52, queued line at 18:53). **Impact M · Effort S.**
**Touches:** `MessageLine.svelte`; seal time comes from the outbox (`line_updated`), no protocol change.

### P4. "Who can read" panel replaces the bare nick list
**What:** The right panel's header becomes **Who can read #offshore** with a sentence ("4 people, you
included. Only they can add someone." / "Anyone on jpod can join and read from then on."). Each
member shows when they arrived ("sees from 21:20") and whether *you* compared fingerprints. Below the
list, three short blocks: **Rest of the network**, **Earlier members**, **The server**, each one or
two plain sentences from SPEC §13/§13.1, plus "What the server sees, in full →". A footer states the
two rules newcomers most often get wrong: no history for newcomers; 14-day server retention.
**Mockup:** `channel-dark.png` right panel. **Impact H · Effort M.**
**Touches:** `NickList.svelte` (rename to `AudiencePanel`), `TopBar.svelte` (kind pill: "closed · 4 can
read" replaces the 👥 count).

### P5. Channel details sheet: "Who sees what"
**What:** The ⚙ becomes **Details**, a sheet with tabs *Who sees what · Members · Files · Settings*.
The first tab is a small matrix: rows *Members / Rest of network / Earlier members / The server*,
columns *Name, topic, that it exists / Who is in it / Messages and files*, cells with a filled, half
or empty dot **and a sentence**. The dot is never the only signal. Beside it: **Its tag** ("if someone
mentions a #offshore with a different tag, it's a different channel with different people"), **How long
things last** (server 14 days; this Mac until you leave, encrypted at rest or not; others' devices up
to them), and **Add someone**. A grey box contrasts the other kind ("If #offshore were listed instead…"),
which teaches open vs closed better than any onboarding. Settings (rename, mode, group) moves to its
own tab, unchanged.
**Mockup:** `details-light.png`. **Impact H · Effort M.**
**Touches:** `ChannelSettingsDialog.svelte` (becomes a tab), new `ChannelDetails.svelte`, `TopBar.svelte`.

### P6. "What the server sees" view
**What:** A per-network sheet (from P4/P5 links, the network ⋯ menu, and `/privacy server`) with *It
never sees* and *It can see*, the second written without euphemism: timing and sizes; **which
mailboxes your device polls from which IP, and so who shares a group with whom**; files' approximate
size, uploader and downloaders; that the network exists. A dark block shows **your last message as the
server has it**: a truncated mailbox ID, size bucket, time, "not a commit", ciphertext. A warm callout
separates math from promises: "Promises not to log IPs… That last line is the operator's word, not
math." Tabs for *network* (what other members can infer, SPEC §13.1) and *This Mac* (at-rest status,
notification previews in macOS's database, residue in backups, SPEC §9.1).
**Mockup:** `server-light.png`. **Impact H · Effort M** (static copy keyed to protocol version, plus a
little `dev_info`-style data that is already safe to show: outer ID prefix, bucket, time).
**Touches:** new `PrivacySheet.svelte`; `DevDialog.svelte` shares data plumbing.

### P7. Invite and join as one shared path, ending in a comparison
**What:** Both sides see a numbered path with live state. Inviter: *Link made* (single-use, 7 days, no
server password in it) → *You sent it privately* → *A request arrived, calling itself "granny"* (with the
honest line "your rainshadow let it in on its own, because it was open") → **Compare fingerprints** →
*Mark as compared (only on this Mac)*. Joiner: *Link from tahlequah* → *Request left in the drop* → *Let
in by the link's fingerprint* → **Compare with tahlequah**, plus "You can see now / You can't see". The
fingerprint is big, in four-character groups, meant to be read aloud. "It doesn't match…" leads to
leaving and warning the inviter out of band. The giant "Copy invite link" button stays, but on step 1.
**Mockup:** `invite-dark.png`. **Impact H · Effort M.**
**Touches:** `InviteDialog.svelte`, `JoinNetworkForm.svelte`, `MiscDialogs.svelte`; uses `pending_joins`
and `invites` (C9).

### P8. Add-to-channel shows consequences first
**What:** The invite-to-channel picker shows each candidate's context ("left #offshore today 10:14",
compared or not) and an **If you add scarlet** preview: will see / won't see (with real counts: "the 6
messages and 1 file since 10:14"), the exact seam everyone will see, and what the rest of the network
can infer. The command is in the footer.
**Mockup:** `invite-channel-dark.png`. **Impact M · Effort S.**
**Touches:** `InviteToChannelDialog.svelte`.

### P9. Local "compared" marks
**What:** A per-member, local-only flag, *compared on <date>* (`/verify <nick>` in both clients). It
appears quietly in the audience panel and pickers, and **resets loudly if that member's fingerprint ever
changes** (a re-join gives a new key): "granny's key changed since you compared. Compare again?" It is
never sent and never shown to others.
**Why:** Today the fingerprint check is ceremony with no memory, so nobody does it twice.
**Impact M · Effort M** (core: a small local table keyed by network + member ID + fingerprint).
**Touches:** `NickList`, whois popover, pickers; core store.

### P10. Smaller honesty fixes
- **Remove the presence-looking dot** for queries; use a hollow ring (a DM glyph, not a status).
  Keep green only for the server-reachability footer, written out as "jpod.example · 2s ago". *(H · S)*
- **File cards state expiry:** "On the server until 23 Dec, then only in copies people opened. Kept on
  this Mac." After expiry, without a local copy: "Gone from the server on 23 Dec." *(M · S;
  `FileCard.svelte`; needs the line's server time, already known.)*
- **Closed channels lose the padlock.** The **tag is the marker**: `#offshore ~n7edv4`, tag in faint mono.
  Invite-only listed channels get a faint word `invite`, not an icon. *(M · S; `Sidebar.svelte`)*
- **Edits say what they can't do:** the `(edited)` tooltip reads "Everyone who received the original
  still has it." *(L · S)*
- **At-rest status in the sidebar footer** only when it's off: "this Mac: not encrypted at rest ·
  turn on". One exception, stated once, linked to Settings. *(M · S)*

## TUI follow-through

Carries over, same words:
- **Audience line** in the status bar: `[sealed → blackberry ruffles granny +you]`, collapsing to
  `[sealed → 23]`.
- **Seams** as notices with their consequence on a second dim line:
  `-- granny added by blackberry · 5 can read from here on` /
  `   granny sees what follows; earlier history is not shared`.
- **States**: `◷` queued, nothing for sent, `!` failed, as today. `/why <msgid>` prints the path
  (sealed for…, in the drop on…, "rainshadow can't know who read it").
- **`/privacy [server|network|here]`** prints the same matrix and lists as P5/P6, as text.
- **`/verify <nick>`** and a `✓` after compared nicks in the nick list; a loud notice when a compared
  key changes.
- **`/network invite`** prints the five steps with the current one marked, and the fingerprint in
  groups of four.

Shouldn't carry over: the hover popover (the TUI has `/why`), the dot glyphs in the matrix (use words:
yes / partly / no), and colour as the only carrier of meaning anywhere.

## Risks and open questions for the owner

1. **Copy is a liability.** Every sentence here is a security claim. It must be versioned with the
   protocol (P6 says "Based on SPEC §13 for this version") and reviewed whenever SPEC §13/§14 changes.
   I'd keep these strings in one module next to the protocol constants, with tests that fail on a
   protocol bump.
2. **Disclosing leaks may scare people.** "The server could link devices that share a group" is true
   (M6) and unusual for an app to admit. My view: the audience here is a few people who trust each
   other, and candour is the product. Your call how prominent it is.
3. **Seams need core events** (actor, reason, "removal in progress") that don't exist yet for leaves.
   Without them P2 is half-done, and a half-done seam lies by omission.
4. **"Compared" can give false comfort.** It's only as good as the comparison. It must never be phrased
   as "verified" or "trusted", and must reset on key change. L5 (no epoch-authenticator gossip) means
   a forking server still goes unnoticed. Worth stating in P6 until fixed.
5. **Counts like "the 38 messages above"** come from local history, which can be incomplete (paging,
   joined late). Where the count isn't known exactly, say "earlier messages" instead.
6. **The origin card** ("tahlequah made #offshore on 2 Dec") is only known to members who were there. Late
   joiners should see "You joined here" instead, never a guess.
7. **Audience line on big open channels** risks becoming noise. The collapse rule (names up to ~6,
   then a count) needs testing with real networks.

## Files

- `mockup-channel.html` → `channel-dark.png`, `channel-light.png` (`#light`)
- `mockup-details.html` → `details-light.png`, `server-light.png` (`#server`)
- `mockup-invite.html` → `invite-dark.png`, `invite-channel-dark.png` (`#channel`)
- `render.cjs`: `node render.cjs [prefix]` re-renders the PNGs (Playwright from the desktop app's
  `node_modules`).

![details](details-light.png)
![server](server-light.png)
![invite](invite-dark.png)
![add to channel](invite-channel-dark.png)
