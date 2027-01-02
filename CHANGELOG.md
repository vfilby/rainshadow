# Changelog

Versions are `MAJOR.MINOR.PATCH`: MAJOR.MINOR is bumped by hand (`scripts/bump.sh`, which
turns "Unreleased" into that version's section) and PATCH counts the commits since, so every
build on main is a release `vX.Y.Z` on GitHub (the macOS app, and images tagged `X.Y.Z`,
`X.Y` and `latest`; docker/README.md). This file has a section per MAJOR.MINOR; each GitHub
release lists its commits.

## Unreleased

### Arrange your sidebar

You can put your networks in your own order, sort channels into sections of your own, and
reorder channels and sections. Only you see it, on all your devices; channels you haven't
placed stay under their shared group. On the desktop, drag things in the sidebar or
right-click a channel or section; everywhere, use `/move up|down`, `/section <name>`,
`/section rename <name>` and `/layout reset`. See
[Arrange your sidebar](https://github.com/vfilby/rainshadow/wiki/Channels-and-direct-messages#arrange-your-sidebar).

### Fixed: words pasted after a link no longer end up in it

Pasting a whole line such as `/network create <link> Day2 vince` into a link field glued
`Day2vince` onto the creation ticket, and the server refused it as unknown. A space after a
link now ends it; only a line break or a pane border still counts as a wrapped link. In
`/network join` and `/network recover`, extra words between the link and the nick are now an
error.

### Bots can share files

The bot gateway can now share and fetch files. A bot program shares one with `POST /v1/file`
(the file base64, a name and an optional caption) and gets the bytes of a file someone shared
with `POST /v1/file/get`. In forward mode, an answer can carry `"files"`. Files are on by
default; run the gateway with `--no-files` (`RAINSHADOW_BOT_NO_FILES=true`) to refuse them.
See [Bots](https://github.com/vfilby/rainshadow/wiki/Bots#share-and-fetch-files).

### Paste images and attach files in threads on your phone

On iPhone, pasting an image into the message box (from the edit menu, ⌘V, or a keyboard
sticker) sends it, the same as picking a photo. The paperclip is now in thread replies too,
on iPhone and Android, so files and photos can go into a thread. Also on iPhone, the area
behind the keyboard's rounded corners is now the message bar's colour.

### Pictures beside nicks

Members can set a picture that the desktop app, iOS, and Android show beside their nick:
on their messages, in the member list, and on their card. Members without one get an orca
on a disc coloured from their member ID, the same colour on every app. Set yours in the
apps (**Change picture**) or with `/avatar <path>` in the terminal client; `/avatar clear`
goes back to the orca. You have one picture for every network and device. Apps crop it to
the centre square and shrink it to 256 × 256 before sending.

Bots get theirs with `rainshadow-bot run --avatar <file>` (`RAINSHADOW_BOT_AVATAR`), or from
the bot program with `PUT /v1/avatar` and `DELETE /v1/avatar`.

The picture is a network message like a nick, sent again for each newcomer, so no server
change is needed. Clients from before this release show no pictures. The server can tell
that someone on a network set a picture (a 64 KiB message) but not who or what.

### Dates on older messages

Messages from today show the time; older ones show the date and time, in every client. In
the terminal client the time column widens only while a buffer shows an older message;
`/set timestamp_old` changes its format.

### `/whois` finds people with two devices

Commands that name a member (`/whois`, `/query`, `/kick`, `/op`, `/invite` and the rest)
said "no such nick" for anyone using rainshadow on more than one device. They find them
now.

### Bots

`rainshadow-bot` runs a bot: a member with its own identity that a program of yours drives
instead of a person. It joins a network on an invite link (`rainshadow-bot join`), you add
it to channels with `/invite`, and `rainshadow-bot run` keeps it online and serves a small
HTTP API on `127.0.0.1:7880`: an event stream, and routes to post, reply, react, read
history, and join or leave channels. A bot program that is a single web handler can have
each event POSTed to it instead, signed with HMAC-SHA256, and answer with what to post.
`--channel`, `--no-queries` and `--read-only` narrow what the API hands out. The gateway is
in the Linux tarballs and the image `ghcr.io/vfilby/rainshadow-bot`
(`docker/bot.compose.yaml`).

Members see a bot marked as one: `(bot)` in `/whois` and in channel join notices, **bot** in
the nick list (terminal) and member list (desktop), and a note in the network buffer, the
first time, that whoever runs it can read every channel it is in. The mark is the bot's own
claim. Clients from before this release show a bot as an ordinary member.

The gateway decrypts and stores everything in the bot's channels. Run it where you'd keep
those messages, not on the host of your rainshadow server, which is built to see none of
them. The wiki page "Bots" covers setup, both kinds of bot program, and that choice.

### A bot can say it is working

While a bot works on an answer, it can show what it is doing: "orcabot is thinking…" or
"orcabot: searching email…", dimmed. In the desktop app, iOS and Android it sits under the
newest shown message of the thread it is answering, so a reply inside a thread gets it rather
than the thread's first message (click or tap it to open that thread), at the bottom of the
thread when that is open, and at the bottom of the conversation when it answers no message or
no message of that thread is shown; the terminal client shows it above the input. A bot program sets it with
`POST /v1/status` (`{"buffer", "text", "thread"?}`; `null` clears it), at most once every 3
seconds and ten times a minute per buffer, and forward mode can do it by itself with
`--forward-status`. It clears when the bot answers, when the bot clears it, or 2 minutes
after the last update; each refresh keeps it up, however long the bot works. It is one encrypted message per
update: never stored, never a notification. A client that missed a bot's announcement
(offline too long, or too old at the time) learns that the member is a bot from its first
activity line and says so once, so no bot ever re-announces itself on a schedule.
Desktop: Settings, "Show bot activity" turns it off. Clients from before this release
ignore it.

### A bot's messages need the push relay list

A bot gateway has no push relay of its own, and wakes members' phones only through relays
named in `RAINSHADOW_PUSH_RELAYS`. Without it, the bot's messages notify nobody.
`docker/bot.compose.yaml` passes the variable through, and the wiki page "Bots" says what to
set it to.

### `/network invite <name>` shows the link

In the desktop app, `/network invite jeeves` made an invite, threw its link away, and
showed the invites list, leaving an unused invite you couldn't send. It now opens the invite
dialog on the Copy step with the new link, like Invite someone… does.

### Webhook entries wake all of your devices

With notifications set to everything in a channel with a webhook, only one of your devices
was woken for its entries: each device told the server to wake itself and other people but
not your other devices, and the server keeps one list per hook, so the device that told it
last won. Each device now lists all of yours that asked. Every one of your devices needs this
release.

### A device that missed a webhook asks for it

A device that was on a release from before webhooks when a hook was added to a channel
skipped the announcement, and from then on dropped every entry from that hook without a
word. Now, when entries arrive from a hook it doesn't know, it says so in the channel and
asks there; the channel's creator or an op who is online announces the hook again, and
entries show from then on. What was dropped before that comes back with `/device history`
from one of your devices that had the hook. Members that answer need this release.

### `/device history` asks every device and says how it goes

`/device history` used to ask one of your other devices, the one that linked this one or else
the first in the list, so if that one was closed or gone, nothing happened and nothing said
so. It now asks all of them: whichever is open answers first, and the others stand down when
they see that answer. How it goes shows as small notices in the conversation you typed it
in: which devices were asked, a note if none has answered after 2 minutes, then how many
messages arrived and from which device (or that nothing new did), and each conversation that
got messages says how many. The desktop, the TUI, iOS and Android all pass the conversation
along; an older app still gets the notices in the network buffer.

### Webhook entries come with history from your other device

History one of your devices sends another (a newly linked device, a channel your other device
brought this one into, `/device history`) now includes webhook entries. Before, it left them
out, so a channel only a hook posts to, like a CI channel, stayed empty on the device that
asked. Both devices need this release: the one that answers sends the entries, the one that
asks keeps them. Once both have it, `/device history 7` on the empty device fetches them.

### Desktop: font and text size

Settings → appearance on the desktop lets you pick the message font (System, Serif,
Monospace, or a Custom family installed on your computer), the message size, and a new
**Text size** for the whole window (80% to 200%, as webview zoom, so every panel and dialog
scales). ⌘= and ⌘- step the text size and View › Actual Size resets it; the keys sheet
(⌘/) lists them. The message size slider now reaches the Letter layout too (it was fixed at
14.5 px), and its range is 10 to 24 px everywhere. `settings.json` keeps `monospace` from
older files: it becomes `message_font`.

### Desktop: links open

Links in messages and topics are clickable on the desktop: a click opens the link in your
default browser, and `o` on a selected line opens its first link (`o` still opens the file
on a file line). Only `http` and `https` links open; the app never fetches a link itself and
its own window never navigates. The URL is still shown after any label that differs from it.

### Notifications on Android

The Android app gets notifications through [UnifiedPush](https://unifiedpush.org): a
distributor app on the phone (ntfy, Sunup, NextPush, …) hands rainshadow an address, and
other members' apps ask the push relay to post there, encrypted to the phone (SPEC §8.9).
Still no Google Play services. Settings → Notifications has the same choices as iOS, plus
"Delivered by". `/notify block` works on Android.

- The push relay reaches three kinds of address: APNs (as before), Web Push (new) and FCM
  (new, for a future Play-services build; the Android app has no FCM path yet). The relay
  makes its VAPID key on its first start (`key list` prints it); Android builds pin its
  public key (`RS_PUSH_VAPID_KEY`) next to the relay's URL and HPKE key. The relay posts
  only to `https` endpoints on public addresses, never follows redirects, and can be held
  to a host allowlist (`--webpush-hosts`). FCM needs a Firebase service account
  (`--fcm-service-account`).
- Caps changed layout (an address instead of an APNs token). The relay still opens the old
  layout, so iOS builds from before keep working through the upgrade; **deploy the relay
  before shipping clients built from this release**, or their caps won't open.
- The desktop app notifies on Windows and Linux as well as macOS; the docs said macOS only.

### Webhooks

Server and clients change together (API v4 stays; the server gains routes and schema 5,
clients an envelope version). A channel with a webhook needs every member on this release:
older clients ignore webhook entries but count them toward the join cap (SPEC §8.12).

- `/hook add <name>` in a channel makes a webhook: a link for whatever will post there
  (`rainshadow-hook send` in a script or a GitHub Actions step, or `rainshadow-hook serve`
  in front of a provider that can only POST plain webhooks, with `--secret` for
  GitHub-style signatures). Entries show as lines from `~name`, formatted for GitHub,
  Grafana and Alertmanager payloads and Slack-style `{"text"}`. `/hook list`, `/hook link`,
  `/hook remove`. The channel's creator or a network op adds hooks to a listed channel; any
  member to a secret one.
- The server never reads a webhook payload: the sealer encrypts it to a key that belongs to
  the channel's current MLS epoch (every member derives it, SPEC §4), and the server only
  appends the sealed entry into that epoch's mailbox. A member removed from the channel
  can't read later entries, and the hook's delegated key is retired after every removal.
  The hook's maker holds a root key that takes the hook back if someone with an old key
  moves it. What the server learns about a hooked channel is in SPEC §13.
- Phones that want every line are woken for webhook entries: the server posts wakes to
  relays on its `--push-relays` list (`RAINSHADOW_PUSH_RELAYS`); empty by default.
- New binary `rainshadow-hook`, in the Linux release tarballs; new server options; schema 5
  (migrated in place).
- Desktop: the `/hook` commands work there too. `/hook add` and `/hook link` open a sheet
  with the link and a Copy button (concealed and cleared like a device link; nothing goes
  into the buffer); `/hook list` and `/hook remove` print in the channel. The command
  palette lists them. Phones show webhook entries but don't manage webhooks yet.
- Every webhook entry stands on its own: it keeps its name and time, and is never folded
  into a run with the entries around it the way a person's quick successive messages are
  (desktop, iOS and Android). Before, a busy hook read as one long message.
- The repository's own CI posts to a rainshadow channel through a webhook
  (`.github/workflows/notify.yml`): pull requests as they open, come out of draft and
  close, and each build on main as it finishes.

### Notification bursts, one entry per message

No protocol or server change. The push relay's limits and payload changed; update the relay
and the iOS app together to get the new lock-screen behaviour (each works with the other's
old version, with the old behaviour).

- A burst of messages reaches your iPhone whole. Before, a member could wake you at most
  once a minute per conversation and the rest were dropped. Now each member has 20 wake-ups
  per conversation that refill over a minute; when they run out, that member's wake-ups
  there pause for a minute, and the notification that hit the limit says that more messages
  are waiting. The iPhone as a whole takes 60 message notifications a minute across all
  conversations before the same pause. Relay: `--sender-burst`, `--device-burst`
  (`sender_burst`, `device_burst`; 0 turns a limit off).
- With **Network, channel and who** or **The message itself**, each message is its own
  notification, grouped by conversation, in the order it was sent. Before, one collapsing
  entry replaced the last. With **Only that something happened**, the one entry now counts
  the messages since you last opened the app ("7 new messages"). Opening the app clears
  the lock screen.
- Every client sends its wake-ups for one conversation in order, 250 ms apart at least,
  despite the random delay before each.
- iOS Settings: the note under Notifications no longer says previews are unverified; they
  have been signed since 0.2.9x.

### The joiner's fingerprint, where the inviter is looking

No protocol or server change. Existing data directories load as they are.

- When your app admits someone on your invite, it now shows their fingerprint next to yours
  right away, so the comparison happens then and there. The network's chat gets a second
  notice after "invite accepted: … is joining" with both fingerprints, in every client.
- Terminal: the same block lands in the buffer you're in, with the `/verify` command to run
  once it matches. Before, the only route was `/whois <nick>`, mentioned once in the step list
  printed when the link was made.
- iOS and Android: a toast says who joined and shows their fingerprint; the member's page
  under **People** has the compare button, as before.
- Desktop: unchanged (the invite dialog already shows the comparison); the notice in the
  network buffer is new.
- Until the joiner's first message, they appear as the first eight characters of their
  member ID. Marking them by that name works and the mark stays when their nick arrives.
- Core: `Event::InviteAdmitted` (`invite_admitted` for the apps) with the joiner's member,
  nick, how they show right now, both fingerprints and the invite note.
### Desktop: emoji by name, the conversation at the left, panels you can resize

No protocol or server change.

- **Emoji by name.** In the composer, `:` and the start of a name (`:tada`) lists matching
  emoji; ↑↓ choose, ⇥ or ↩ inserts, Esc keeps typing. A complete `:joy:` becomes 😂 as the
  closing colon is typed. Names are the usual shortcodes (`:+1:`, `:fire:`) and the Unicode
  names in `snake_case`; the list is generated by `scripts/gen-emoji.py`. The reaction
  picker's "other…" field finds emoji by name the same way.
- **The reading column sits at the left** of the conversation instead of being centred,
  so a wide window no longer has an empty band down its left side.
- **Resizable sidebar and thread panel.** Drag the line between either and the
  conversation; double-click it to go back to the default. From the keyboard, ← → step
  16 px, Home and End go to the limits. The widths are GUI settings (`sidebar_width`
  180–480 px, `thread_width` 320–900 px); the conversation keeps at least 360 px.

### Android: no passcode if you want, biometrics offered again, screenshots allowed

No protocol or server change. Existing data directories load as they are.

- The Android setup screen has **Continue without a passcode**. Your data is then protected by the phone's screen lock only, and the app stays open when you leave it instead of asking for the passcode every time. Settings has **Set a passcode…** to add one later and **Remove passcode…** to drop it (the current one is needed). Erasing a device without a passcode needs none.
- If the phone can do fingerprint or face unlock and it isn't on, the app asks once after a passcode unlock whether to turn it on. Before, a biometric prompt dismissed during setup left it off silently, and the switch was only in Settings.
- Screenshots and screen recordings are allowed by default, so a screenshot of an error can be sent to whoever is helping. **Block screenshots** in Settings turns the old behaviour back on. The block only ever stopped this phone's own screenshots.
- Core: `open_plain`, `add_passcode` and `remove_passcode` calls, and `app_info.encrypted`.

### Post-quantum status page

- The wiki's Post-quantum page says what already resists a quantum computer, lists every
  classical primitive that remains, and tracks what the OpenMLS 0.10 upgrade, the final MLS
  ciphersuite code points, and ML-DSA signatures wait on. SPEC §12 and §14 and the Security
  deep dive now state the signature roadmap accurately: the MLS draft offers pure ML-DSA-44,
  not a hybrid, and OpenMLS 0.10 is a protocol break.

### Pairwise checks for secret channels, self-healing join slots

No protocol bump and no server change. This release works with 0.2.94 clients and servers, in any mix. Existing data directories load as they are.

- Members now also compare the state of secret and invite-only channels, pairwise: a client tells up to 3 other members of the channel what it sees, each inside a private conversation it already has with them. A member whose copy differs sees the same warning as for open channels. Nobody outside the pair learns who is in the channel. Private conversations themselves are still unchecked (#8, narrowed).
- When someone fills an open channel's join slots with junk, a member's client moves the channel to a fresh state after a minute, and the channel takes joins again. If the flooding goes on, the wait doubles each time, up to an hour, so it can't make members commit without end. Someone turned away while the slots are full is told to try again later or ask for an `/invite` (#11, narrowed).
- The "has joined" line for a newcomer to the network counts people again, not devices. With two members and one of them on four devices it said "5 can read from here on"; it now says 2, like every other join and leave line.

### KeyPackage stores only their device can fill, invitations other members can't see

Server API v4 and database schema 4. Update the server and every client together: a client refuses a server with another API version. Existing data directories and server databases carry over on their own.

- Each device's KeyPackage store is bound to the device's key in the network. Only the device can put KeyPackages there or read how many it holds, and taking one needs a token only network members can work out. Another member can no longer fill a store with junk or watch it to tell when someone is invited (#4, narrowed).
- A store keeps a last-resort KeyPackage. When its one-time KeyPackages run out, or after 32 have been taken in an hour, inviters get that one, so emptying someone's store no longer stops anyone from inviting them (#4).
- Each KeyPackage names the inbox its invitation goes to, and only whoever takes it learns that inbox. A device starts a new inbox every 2 days and after every removal from the network. Other members can't see when someone is invited unless they take one of that device's KeyPackages (#3, narrowed).
- Invitations are padded to at least 64 KiB, so groups of up to a few dozen people look alike.
- The unauthenticated `GET /v2/kp/count` is gone; the count is `POST /v2/n/kp/count`, signed by the device.
- After the update, each device fills its new store on its first start and reads its old inbox for 30 more days. An inviter that finds a device's new store empty takes a KeyPackage from the old one until those expire.

### Signed notification previews, rollback-proof encryption at rest, Dev panel fix

No protocol bump, but notification previews, the iOS extension's bridge call and the encrypted file format changed. Update every client and the iOS app together. Encrypted data directories update themselves on their first start; older builds can't read them afterwards.

- Notification previews are signed by the sender's device. The iOS app keeps, for each conversation that can wake it, the list of member devices and their names; the notification extension shows a preview only if one of them signed it, and uses its own names for the sender, channel and network. A member can no longer post a preview in someone else's name (#16).
- Encrypted data directories refuse a file put back from an older copy, a whole directory put back from a backup, and a plaintext directory left where an encrypted one was. Each file carries a counter, the latest counters are kept in the directory, and the highest counter is also kept outside it: in the Keychain on iOS, in `rainshadow-at-rest` in the preferences folder for the desktop app and the terminal client (`~/Library/Preferences` on macOS), and beside the data directory on Android. File sizes, counts and dates still show (#28, narrowed).
- The desktop Dev panel showed nothing for a network where someone has two devices. It now lists every device, and shows an error instead of a blank sheet if anything fails.

### Epoch gossip, push batching, accepted limitations

No protocol bump: older clients skip the new gossip message. Existing data directories load as they are.

- Members compare epoch authenticators between the network group and open channels. A member whose copy of a group differs from another member's, or who hasn't caught up 5 minutes after someone else moved on, sees a warning in that conversation: the server may be showing members different histories. Secret and invite-only channels and queries aren't gossiped, so they stay unchecked (#8, narrowed).
- The push relay sends pushes in batches, in random order, at a jittered interval. New `--batch-window` flag (`batch_window`, `RAINSHADOW_PUSH_BATCH_WINDOW`; seconds, default 3, 0 turns batching off). A push waits at most two windows (#15).
- M6 (#7), push metadata (#15), secrets in app runtimes (#20) and any device is you (#24) are accepted limitations, listed after the known-limitations tables with the reasons. The server guide explains how to front the server with an Oblivious HTTP relay.

### Signed group mailboxes: no junk commits from outside a group

Server API v3 and database schema 3. Update the server and every client together: a client refuses a server with another API version, and the server refuses commits from older clients. Existing data directories and server databases carry over on their own.

- Each epoch of a group now has two signing keys derived from it: a member key only the group's members hold, and a join key an open channel publishes for joiners. A group's mailbox address is bound to both, and the server takes a write there only with a signature by one of them. Ex-members, network members outside the group and anyone who saw a write in transit can no longer post junk commits that block membership changes or external joins (#11).
- The server no longer flags commits and can't tell members' commits from their messages, except by size. It caps only external commits, at 16 per epoch, and doesn't store the same signed write twice (#10, narrowed).
- A joiner skips anything ahead of its join that isn't a commit for its group, so junk from outside can't make it back off and leave its leaf behind (#13). A network member can still stall external joins to an open channel until a member's next commit; that stays listed.
- Key squatting (#5) is not fixed: the server can't tell which epoch follows a removal, so it has nothing to check a key rotation against. Its write access no longer reaches any group's mailbox.
- After the update, each group's current mailbox moves to its new address on the client's first start, the old one is read once (messages and commits), and open channels republish their join info in the new format. Until a member of a channel has been online with the update, joining it says so and waits.

### Per-sender wake limits, secrets as bytes, device link codes, recovery at first use

Wake caps, wake requests, device links and the phone apps' bridge calls changed shape. Update every client, the push relay and the apps together. Existing data directories load as they are.

- Wake caps are sender-bound: each member's device gets its own slot and token, and the push relay allows one wake-up a minute per slot and drops the rest instead of folding them in, so one member can't spend your notifications or replace another member's preview. `/notify block <nick>` stops one member's devices from waking yours in a conversation; `/notify unblock <nick>` undoes it. The relay learns only a slot number per cap (#17).
- The phone apps pass passcodes and the Android biometric key to the core as bytes they wipe after the call, never as JSON text. The iOS notification extension reads the notify keys only while it opens a preview and wipes them after. The passcode field itself still holds what you type (#20).
- A device link adds nobody by itself: the new device shows a 6-digit code, and you type it on the linking device (`/device confirm <code>`, or the code field in **Add another device**). A thief with your link sees a different code (#24).
- Creating or joining a network without a recovery key suggests setting one up; the phone apps open their recovery screen once. `/recovery skip` or **Don't ask again** stops the reminder (#24).
- The "IDs in error text" limitation is gone: since 0.2.77 no request path or query carries an ID.

### Old clients retired: device-capable joiners, header routes only, envelope version 1

Clients older than 0.2.73 can't use servers from this release and can't read the envelopes it writes. Update every client and the server.

- Joiners whose client predates several devices per member are always refused, and every member rejects an Add of such a leaf. The `REQUIRE_DEVICE_CAPABLE_JOINERS` gate is gone (#25).
- The server no longer answers the old routes with IDs in the path; they return 404. Clients no longer fall back to them, and report that a server without `ids-in-headers` is too old and needs updating (#55).
- Operator guide: request paths carry no IDs, so the proxy-log advice is now "don't log the `X-Rainshadow-Id`, `X-Rainshadow-Net` or `Authorization` headers" (#55).
- Clients write envelope version 1, which binds the version byte. They still read version 0, so stored entries, slots and files stay readable (#29).

### Five issues: query close, invite-only lock, IDs out of paths, envelope version, test temp dirs

- Closing a query (`/part` or `/close` in a DM) now hides it on that device instead of deleting its group. Before, the other person's later messages went to a group you no longer held, and reopening could start a group they never joined. A new message or `/query` brings the DM back in the same conversation, and closing works offline (#52).
- Invite-only channels are now locked inside the channel's own encrypted group, not only in the network directory. A member whose app hadn't yet seen the switch to invite-only can no longer reopen the channel to self-joins. If some members still run an older version, `/mode invite` names them, and the lock applies once they update (#12).
- Clients no longer put mailbox, slot, key-package, invite or network IDs in request paths: every such route has an ID-free twin that takes the IDs in `X-Rainshadow-Net` and `X-Rainshadow-Id` headers. Servers advertise `ids-in-headers` in `/v2/info` and keep the old routes; clients fall back to them on older servers (#9).
- Envelope version 1 binds the version byte into the seal's associated data; clients read versions 0 and 1 and still write 0 until every client reads 1 (#29).
- Server tests use unique temp dirs, so parallel tests no longer delete each other's database (#51).

### Recovery key (SPEC §3.3)

- A recovery key, shown once and stored nowhere, that outranks your devices: `/recovery setup`. From it comes an X-Wing account key; each network gets a fresh Ed25519 recovery key sealed to it and published in the network log as your binding, once every member's client knows recovery (`RecoveryCapable`).
- Gating (on by default, `/recovery gating on|off`): removing one of your devices, or leaving a network with other devices of yours on it, needs a permission signed by the key, so a stolen unlocked device can't lock you out. A gated device ignores a sibling's "I left the network".
- Recovery: any member makes a link with `/recovery link <nick>` (or from the member's card); on a new device `/network recover <link> <nick> --key <key>` readmits the identity, removes every other device it had in the same commit, and turns gating on. Former members come back the same way.
- `/recovery rotate --key <old>` replaces the key; `/recovery status` shows which networks are protected; `/recovery forget` drops the key held in memory (10 minutes after typing it).
- All clients: Settings → Recovery, a recovery-link sheet with a QR code, key prompts where removal or leaving needs it, and recovery links in Join a network. `/device remove` and `/network leave` take `--key`.
- Closes the "any device is you" takeover in #24; a stolen device can still read and send until it is removed.

### The open list, worked by a team

- A kicked or departed member's ID can't be added to the network again; joiners learn former members from the adder (#32).
- Unmatched Welcomes (a KeyPackage used twice) are counted and reported in the network buffer; stores are topped up (#22).
- Every leaf advertises device support, so a later release can refuse joiners from clients that predate devices; gate off for now (#25, partial).
- `/server move` checks the new address with a hash of each network key instead of the key; new server endpoint `POST /v2/n/{net}/key/probe`; `--force` for servers that predate it (#19).
- Encryption at rest: after a failed migration recovery the client refuses further saves until restart instead of writing files the next open would replace (#21).
- Operator guide: how to keep request paths out of Caddy, nginx and Cloudflare logs (#9, docs part).
- Notification previews are timestamped and bound to the wake cap; the iOS extension drops previews older than an hour (#30).
- Push relay: per-IP request limits, bad-token pause and bulk slowdown; new `--source-rate`, `--source-burst`, `--bad-token-burst`, `--trust-proxy` (#18).
- Devices retract replaced wake caps at the push relay (`POST /v1/retract`); a quiet conversation sends no wake cap (#17, partial).
- A network kick removes the member from the kicker's channels in the same call, not 10 s later (#6).
- Ops' clients remove network leaves from joins that never finished (no nick within 10 minutes) (#27).
- Query groups converge when two of my devices open the same query at once: lowest group ID wins, SPEC §8.3 (#26).
- Security: `Secret32` and `SealKey` are no longer `Copy` and are wiped when dropped; notify seeds never pass through an unwiped buffer (#31).
- Inline images: the core refuses images whose header says more than 8192 px on a side; the iOS app downsamples previews to 2048 px like Android (#40).
- Android: biometric unlock falls back to the passcode cleanly on any Keystore error, and turning it on can no longer be cut off by a lock (#41); the wrapping key crosses the FFI as bytes, never as a string (#20, partly).
- Push relay: one TLS crypto provider (aws-lc-rs, same TLS 1.3 settings as the clients) instead of ring and aws-lc-rs side by side (#35).
- CI: pinned cargo-audit, XcodeGen and segno; every release build runs cargo with `--locked` (#36).
- Terminal client: timestamps formatted with jiff instead of the unmaintained chrono; same formats (#37).
- Markdown: bare-URL parsing is linear in the URL's length, was quadratic in trailing punctuation (#43).

### Linking a device from a phone

- iOS: the device link now lives on the home screen, not only in the sheet. A banner shows
  from the moment the link is made until the new device is in and its history has been sent
  (or the link ran out); tap it for the details. The screen stays on while that runs, so
  auto-lock no longer sends the app to the background, which locks it and stops the upload.
  Closing the sheet changes nothing any more, so it no longer asks first. After an unlock the
  app picks a running link back up.
- Fixed (desktop): a device link pasted into the **New network** sheet left the sheet on
  "Waiting for your other device" after this Mac had joined. Only the **Join** sheet closed
  itself on `network_joined`; both do now.
- Fixed: `/device remove` naming the device you're on told every channel that *you* left
  ("V left #chatter (left the network)"), on your other devices and for everyone else. Only
  that device leaves; you're still there through the others. A device going on its own no
  longer announces a part (a member's devices come and go without a seam, SPEC §3.2), and a
  part your own other device announces is not shown as you leaving. Leaving the network, or
  a channel, still tells everyone as before.

### Server: limits for anyone who can reach it, and batched polling

- Clients poll each server with one `POST /v2/fetch` carrying every mailbox and cursor in the
  body, instead of one `GET` per mailbox every 2 seconds. Fetch IDs no longer appear in URL
  paths that proxies log. Older servers are detected and read one mailbox at a time.
- The server keeps anonymous and keyed requests in separate in-flight pools
  (`--max-in-flight`, `--max-keyed-in-flight`), refuses keyed requests without a bearer key
  before they take a slot, caps small-body routes at 1 KiB before any check, caps open
  connections (`--max-connections`, 1024), drops connections silent for 10 seconds after
  accept, and pings HTTP/2 connections. See Security updates in the wiki.
- Docs: a TLS-terminating tunnel (Cloudflare) sees bearer write keys as well as IDs and IP
  addresses; Tailscale Funnel passes TLS through and is preferred.

### Server versions, and update checks that keep running

- Every client now shows which release each server runs (from `GET /v2/info`) and marks a
  network with an info icon when its server is older than the newest release, since every
  push releases the apps and the server images under one version. Desktop: the icon sits
  beside the network name in the sidebar (hover for both versions; click for "What the server
  sees"), the network menu names the server and its release, and Settings > About shows the
  newest release. Android and iOS: the icon sits beside the network name on the home screen
  and Network details shows the server version and which release it should move to.
  Terminal: `/server list` prints the version. The core re-reads `/v2/info` about once an
  hour and whenever a server comes back, and emits `server_updated` on change.
- The iOS app now checks for updates (it didn't before): a banner opens TestFlight when this
  build is behind, and Settings has **Check for updates**. Android re-checks when the app
  comes back to the foreground and every 6 hours while unlocked, not only after an unlock.
  The desktop app already re-checked every 6 hours; it now also keeps the newest release
  around for the server comparison and emits `update_checked` after every check.
- `check_update` (FFI) and the desktop checker share one implementation
  (`rainshadow_core::update::check`).

### A removed device can be linked again

- Fixed: a device that was removed with `/device remove` and then linked again with a new
  `/device link` came back into the network and its channels, but never back into its owner's
  devices group, so it got no history, and the owner's other networks never followed. Removal
  deleted the device's copy of every group except that one, whose ID never changes, and the
  encryption library refuses to join a group it still holds. A removed device now forgets its
  devices group with the rest, and a Welcome to a group that only lingers in the store (from
  a crash, say) clears it first.
- The network buffer now says when this device offers the network to one of your other
  devices, and when it can't yet because someone on the network hasn't updated.

### Five fixes from the audit's open list

No protocol change; details in SPEC.md §14 and the wiki's Security updates page.

- A group whose saved state holds an encryption key of the wrong length (accepted before
  the 0.2.24 guard) no longer crashes the app on its next membership change or rekey: the
  commit is refused with an error that says to leave and rejoin.
- Phone apps: a call that picked up the engine just as the app locked is cancelled by the
  lock, however late it got going; a lock that still finds data in use says so.
- Server and push relay: requests beyond the in-flight cap are refused at once with 503
  instead of queueing until the deadline. Put per-IP rate limits at a public proxy.
- An op grant naming someone who isn't in the network is ignored.
- Open hands only PDF, plain text, plain images, and MP3/M4A/AAC/WAV/FLAC/MP4/MOV/M4V to
  the OS. Office documents, RTF, EPUB, HEIC, TIFF, Ogg, WebM and Matroska can still be
  saved, not opened.

### Phone apps: the network buffer

iOS and Android list each network's own buffer as a **Network** row above its channels, as
the desktop does. It shows what the core had been writing there unseen: who joined, invites
accepted, your other devices, history sent between them, and errors. Status events for a
loaded buffer appear as lines in it; the client-wide ones (server added, join progress) show
as a toast. Commands work from the row; plain text and channel-only commands are refused
there, and its details are the network's.

### Security audit, second pass (December 2026)

A re-review after the audit fixes landed. No protocol change; details in SPEC.md §14 and the
wiki's Security updates page.

- Joining an open channel checks the GroupInfo's external init key as well as its tree:
  one of the wrong length crashed every member who ran `/join` on that channel.
- Server: a dormant group's mailbox can no longer be locked by registering an invite key for
  its leaked ID; the group's next write takes it back. Invite mailboxes accept 64 entries of
  at most 64 KiB, not a group's 16384 × 1 MiB.
- Clients read at most 8 MiB of any server response instead of whatever the server sends.
- Devices: `/device remove` retries networks whose server was unreachable instead of
  silently skipping them; members who joined after the network's creator can link devices;
  a sibling's Welcome into an offered network must be for that network.
- Push relay: failed requests are logged without the URL (it named the device token); the
  rate table defaults to 16384 devices (`--max-tokens`) so minted caps can't exhaust the
  container's memory; requests get a deadline, an in-flight cap and a header-read timeout.
  Wake caps live 7 days (was 30) and are refreshed every 2.
- The only op can't `/network leave` while others remain, and a de-op that would leave no
  op is ignored by every client, closing the two-ops-at-once race.
- Topics and part reasons are flattened at receipt: a newline in them printed as separate
  system notices in the terminal client. Reactions with control characters are dropped.
- Saving a file never follows a planted symlink; the terminal client links only files it
  would open; a failed quarantine tag is reported and the file isn't opened.
- iOS: "Copy device link" is now local-only and clears after two minutes, like invite links.
- Phone apps: secret replies are built in exact-size wiped buffers; a failed Android array
  copy is an error instead of an empty message body.
- Dependencies: `postcard` no longer pulls the unsound `heapless`; the relay signs with p256
  0.14; `.cargo/audit.toml` rationales corrected; Actions pinned by commit SHA with
  Dependabot; `*.p8` ignored; `SECURITY.md` added and private vulnerability reporting enabled.

### Security audit (December 2026)

A review of the cryptography, the authorization rules, the server and the dependency tree.
No protocol change; details in SPEC.md §14 and the wiki's Security deep dive.

- Clients reject any KeyPackage, commit, Welcome or GroupInfo carrying an encryption key that
  isn't an X-Wing key of 1216 bytes. The libcrux KEM that openmls 0.9 pins panics on shorter
  keys (RUSTSEC-2026-0331), so a hostile member could have crashed the people inviting them,
  anyone joining a channel, or, once merged, every member on their next membership change.
- A message from a past epoch is dropped unless its signer is still the member at that leaf.
  After a kick and an invite that reused the leaf, a removed member's late message showed as
  the newcomer's and could edit the newcomer's lines.
- Being kicked from the network now also ends a member's op and channel-creator rights at
  once, not only when the cascade reaches each channel; before, a kicked op running a
  modified client could remove everyone from a channel during that window.
- Server (schema 2, migrated at start with a backup): an invite mailbox's key can't be
  replaced or revoked by someone else while it is live (409 `invite_taken`), and an invite key
  can't append into a mailbox a network created, or the reverse.
- A join whose inviter went away before sending the network snapshot no longer blocks a fresh
  invite, and channels announced while the joiner waited for the snapshot aren't lost.
- Encryption at rest: a shared file whose bytes happened to start with the encrypted-file
  magic no longer blocks turning encryption on, and a plaintext `local.json` found inside an
  encrypted data dir is replaced by an encrypted one instead of being left there.
- Push relay: a cap can't claim an expiry past the protocol's 30 days, and the caps one
  device's pending push remembers are capped at 64. A relay URL with a path is refused in
  settings rather than silently never used.
- `/deop` of the only op is refused: a network without an op could never again invite,
  kick, or manage listed channels. Make someone else an op first.
- The two FFI calls that hand the phone apps a secret (notify seeds, the Android biometric
  wrapping key) now build their reply in a wiped buffer instead of leaving JSON copies on
  the heap.
- The wiki has a [Security updates](https://github.com/vfilby/rainshadow/wiki/Security-updates)
  page that logs every security fix with the release it shipped in.
- `cargo audit` runs in CI (`.github/workflows/ci.yml`, which also runs the Rust tests);
  `.cargo/audit.toml` lists the advisories the openmls 0.9 pins make unavoidable, with why
  each doesn't apply.

### Versions, builds and updates

- Every build has a version and the commit it was built from: `rainshadow --version`,
  `rainshadow-server --version`, the TUI banner, the desktop app's About box and Settings,
  and the iOS app's details all show e.g. `0.2.17 (3f9c2a1b0)`. MAJOR.MINOR lives in
  `VERSION`; PATCH is the number of commits since it last changed (`scripts/version.sh`).
- Every push to main is a release: the macOS app is attached to GitHub release `vX.Y.Z` as
  `rainshadow-X.Y.Z-macos-universal.dmg` (or `.zip`), for Apple silicon and Intel, macOS 13+,
  and the server and push relay images get `X.Y.Z`, `X.Y` and `latest`. The app is ad-hoc
  signed, not notarized: the first launch needs System Settings → Privacy & Security →
  "Open Anyway".
- The desktop app tells you when there's a newer release: a banner (Download, Later) and one
  notification per version. It asks GitHub at launch and every 6 hours; rainshadow menu →
  Check for Updates… asks now. Settings → Check for updates turns it off (it's the only
  request rainshadow makes to anyone but your servers).
- `scripts/release.sh` is now `scripts/bump.sh minor|major`; the Homebrew formulas follow the
  `vX.Y.0` tags it makes.

### Several devices per person

- Use the same identity (nick, channels, DMs, op status) on a desktop, a laptop and a phone:
  `/device link` on a device that's on the network makes a single-use link, `/device add <link>`
  on the new device (iPhone: paste it into Join a network) brings it in with the last 7 days
  of history; `/device history [days]` fetches more. Reading on one device marks it read on the
  others; leaving a channel or the network leaves it everywhere; `/device remove` takes a lost
  device off (SPEC §3.2, §8.10). Each device has its own keys; others see "added a device"
  with its fingerprint.
- Linking waits until everyone on the network has updated (older clients would drop off the
  network). Nothing to migrate.
- `/device link` in the desktop and iPhone apps opens a sheet with the link as a **QR code**:
  on a phone, Join a network → Scan QR. A Copy button is there for a computer. The link is no
  longer copied or printed unasked. The desktop sheet lists your devices, lets you rename
  this one, and says when the new device is in (the code then leaves the screen).
- Devices have names from the start: until you name one it goes by a made-up name worked out
  from its key, like `amber-heron`, instead of "device e6505720". It is the same in every
  client, and "added a device" / "removed a device" in the network buffer say it next to the
  fingerprint, so everyone can tell a member's devices apart. `/device name <name>` gives a
  device a name of your own; that one stays between your devices.
- `/device remove` takes a device's name as well as its fingerprint.
- Fixed: a newly linked device never learned the names of the devices already there.
- Fixed: the device link sheet said the new device was in and let you quit while its history
  was still being sent, which left it with no messages until the linking device came back.
  The linking device now reports each upload (owed, sending, sent, failed; one per network the
  link replicates to) and the desktop, iOS and Android sheets show **Sending history…** until
  all are done, asking before they close while one is still going out; so does quitting the
  desktop app (⌘Q or the window's close button). A failed upload is retried, and the network
  buffer says when history was sent or couldn't be.
- Your devices are one account on every network. A device you link gets every network you're
  on, not only the one you linked it on, and a network you create or join on one device shows
  up on the others, with your channels and history following as usual. Neither device has to
  be online at the same time. `/device remove` takes a device off every network at once. Your
  devices arrange this between themselves through the groups they already share; the server
  isn't told anything new (SPEC §3.2 "Account-wide devices"). Fixes: a network created on the
  desktop never appeared on a linked laptop.

### Moved to GitHub

- The repository is now https://github.com/vfilby/rainshadow (AGPL-3.0-or-later, `LICENSE`)
  and images are on GHCR: `ghcr.io/vfilby/rainshadow-server`, `ghcr.io/vfilby/rainshadow-push`.
  Existing Homebrew taps: `brew untap vfilby/rainshadow` and tap the new URL. Docker: update
  `RAINSHADOW_IMAGE` if you set it.

### Notifications

- iOS notifications, off until turned on in Settings: mentions and direct messages (or every
  message), and invitations. Other members' apps wake your iPhone through a push relay with a
  cap only the relay can open; the rainshadow server isn't involved and learns nothing new
  (SPEC §8.9, §13.2). The lock screen says "New activity" unless you choose to see the
  network, channel and sender, or the message, which the sender seals to a key on your phone.
- `rainshadow-push`, the push relay: container image (`docker/push.Dockerfile`,
  `docker/push.compose.yaml`) and Homebrew formula (`rainshadow-push`, `--HEAD` until this
  release). `scripts/publish-image.sh` builds both images.
- The TUI and desktop app wake people only through relays in `RAINSHADOW_PUSH_RELAYS`.
- CI: `.github/workflows/images.yml` tests and builds both images.

### Desktop app

- Log layout: the nick column is resized by dragging the line between the nicks and the
  messages (double-click for the default width; ← → when it has focus). The slider in
  Settings is gone; the saved `nick_width` is unchanged.

## 0.1.0 (2026-12-10)

First release meant for running a server for other people.

### Security

- Clients talk to servers over HTTPS only. Plain HTTP is accepted for a server on the same
  machine, and for LAN demos with `RAINSHADOW_ALLOW_INSECURE_HTTP=1`. TLS 1.3, preferring the
  post-quantum hybrid key exchange X25519MLKEM768; redirects aren't followed.
- New data dirs are encrypted at rest from the first run (TUI prompt or `--new-passcode-cmd`,
  desktop setup screen; iOS already did). `--no-encrypt` / "Continue without encryption" opts
  out.
- Poll timing is jittered (±30%).
- Server: request deadline, a cap on requests in flight, a header read timeout, and
  `Cache-Control: no-store` on every response. Database files are owner-only.
- `rainshadow-server ticket` refuses plain-HTTP URLs for anything but localhost.

### Running a server

- Container image (`docker/`): static binary on distroless, non-root, read-only root, health
  check; compose file with an optional, unprivileged Tailscale sidecar that serves the relay on
  your tailnet with no open ports.
- Homebrew: `brew tap vfilby/rainshadow https://git.l.filby.co/vfilby/rainshadow.git` then
  `brew install rainshadow` (terminal client and server).
- The server takes its options from the environment (`RAINSHADOW_*`), serves TLS itself if given
  a certificate (reloaded on renewal), shuts down cleanly on SIGTERM, and has `health` and
  `backup` subcommands.
- `GET /v2/info` reports the server's release.

### Upgrading

- Server databases are versioned. Each upgrade that changes the schema backs the database up
  first (`<db>.schema<N>-<time>.bak`), and a server refuses a database from a newer release.
  Databases from earlier servers are adopted as they are.
- Clients report a client/server API mismatch once, instead of going silently offline.
- Existing client data dirs are unchanged: plaintext ones stay plaintext until `--encrypt` or
  Settings → Encryption.
- A server on plain HTTP across a network has to move behind HTTPS (docker/README.md). Its
  networks follow it with `/server move <old url> <new url>` in each client, which first checks
  that the new address is the same server. Unused invite and creation links with `tls=0` to
  another machine stop working; mint new https ones.
