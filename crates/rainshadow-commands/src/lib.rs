//! Input-line parsing (SPEC §10). Pure: no I/O, fully unit-tested.
//!
//! Shared by both clients: the TUI parses its input line with [`parse`], and the desktop
//! app's composer calls the same parser through a Tauri command, so a slash command means
//! the same thing everywhere. Executing a [`Command`] is each client's job.
//!
//! Also shared: [`markdown`] (how message text is formatted), [`palette`] (the command
//! palette's catalog and ranking) and [`effects`] (what a command does, who sees it, what
//! the server sees, and whether it can be undone).

pub mod effects;
pub mod markdown;
pub mod palette;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "args", rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Command {
    /// Plain text (or `//text`, which sends a literal leading slash).
    Say(String),
    ServerList,
    /// `/server move <old url> <new url> [--force]`: the same server at a new URL (SPEC §6.7).
    /// `force` lets the check show the keys to a server too old for the hash probe.
    ServerMove { from: String, to: String, force: bool },
    /// `/network create [<creation link>] <name> [nick]`; `link: None` means "read it from
    /// the clipboard" (SPEC §7.1).
    NetworkCreate { link: Option<String>, name: String, nick: Option<String> },
    NetworkInvite,
    /// `link: None` means "read it from the clipboard".
    NetworkJoin { link: Option<String>, nick: String },
    NetworkList,
    /// `/network leave [--key <recovery key>]`: leave the current network. The key is needed
    /// when recovery gating is on and other devices of mine are on it (SPEC §3.3).
    NetworkLeave { key: Option<String> },
    /// `/network recover [<link>] <nick> [--key <recovery key>]`, on a new device: take back
    /// the identity in a recovery link (SPEC §3.3). `link: None` means "read it from the
    /// clipboard"; `key: None` means the client asks for it (or has it from a minute ago).
    NetworkRecover { link: Option<String>, nick: String, key: Option<String> },
    /// `/network pending`: list joins waiting for an inviter.
    NetworkPending,
    /// `/network cancel <id>`: forget a pending join.
    NetworkCancel(String),
    /// `/network invites`: list invites I created on the current network.
    NetworkInvites,
    /// `/network revoke <id>`: revoke an unused invite.
    NetworkRevoke(String),
    /// `/network kick <nick> [reason]`: remove someone from the whole network (ops).
    NetworkKick { nick: String, reason: Option<String> },
    Nick(String),
    /// `/avatar <path>`: my picture on every network (SPEC §8.14); `/avatar clear` (`None`):
    /// back to the default. The path is quoted or escaped as for `/attach`.
    Avatar(Option<String>),
    /// `/join #chan [secret]` (`+s` is an alias for `secret`, `open` the default; `closed` and
    /// `+i` are still accepted, the kind's old names). The field keeps the old name: wire and
    /// storage say `closed`.
    Join { channel: String, closed: bool },
    Invite { nick: String, channel: Option<String> },
    Part(Option<String>),
    Topic(Option<String>),
    /// `/rename #new`: rename this (listed) channel.
    Rename(String),
    /// `/mode`: show this channel's mode; `/mode invite` / `/mode open` set it.
    Mode(Option<bool>),
    /// `/group`: show this channel's sidebar group; `/group <name>` files it there.
    Group(Option<String>),
    /// `/ungroup`: take this channel out of its sidebar group.
    Ungroup,
    /// `/move up|down` (`true` = up): this channel one place in my sidebar (into the next
    /// section past either end of its own); in a network buffer, the network.
    Move(bool),
    /// `/section [name]`: file this channel under my own sidebar section (only I see it, on
    /// all my devices); no name: the unnamed one at the top.
    Section(Option<String>),
    /// `/section up|down` (`true` = up): move this channel's section.
    SectionMove(bool),
    /// `/section rename <name>`: rename this channel's section.
    SectionRename(String),
    /// `/layout reset`: forget my sections and order in this network.
    LayoutReset,
    List,
    Names,
    Whois(String),
    Query(String),
    Msg { target: String, text: String },
    Me(String),
    Reply { prefix: String, text: String },
    Thread(String),
    Edit { prefix: String, text: String },
    React { prefix: String, emoji: String },
    /// `/attach <path> [caption]`: share a file. The path may be quoted or have
    /// backslash-escaped spaces (as a file dragged into a terminal gives); `~` is the
    /// client's to expand.
    Attach { path: String, caption: Option<String> },
    /// `/save [msgid-prefix] [path]`: save a shared file (default: the Downloads folder).
    /// No prefix means the selected line's file, else the latest file in the buffer; a
    /// path without a prefix must look like one (`~`, `.` or `/`).
    Save { prefix: Option<String>, path: Option<String> },
    /// `/open [msgid-prefix]`: save a shared file (as `/save`), then open it with the OS's
    /// default app.
    Open(Option<String>),
    Op(String),
    Deop(String),
    /// `/kick <nick> [#chan] [reason]`.
    Kick { nick: String, channel: Option<String>, reason: Option<String> },
    /// `/search <text>`: search local history (current buffer; the client decides scope).
    Search(String),
    /// `/unread <msgid-prefix>`: mark that line and everything after it unread.
    MarkUnread(String),
    Buffer(usize),
    Close,
    Poll,
    /// Toggle the dimmed msgid column.
    Ids,
    /// `/dev on|off` sets dev mode; bare `/dev` shows the current network's IDs (SPEC §10.1).
    Dev(Option<bool>),
    Help(Option<String>),
    Quit,
    // ----- phase R (REDESIGN §11/§12); all local to this device -----
    /// `/network invite <note>`: an invite with a local note saying who it's for (C20).
    NetworkInviteNote(String),
    /// `/catchup`: open the catch-up view (C14).
    CatchUp,
    /// `/done [network]`: mark everything read on the current (or named) network (C14).
    Done(Option<String>),
    /// `/follow [msgid-prefix]`: follow a thread (C15). `None`: the open thread or the
    /// selected line, the client decides.
    Follow(Option<String>),
    /// `/unfollow [msgid-prefix]` (C15).
    Unfollow(Option<String>),
    /// `/notify [all|you|quiet]`: show or set this buffer's notify level (C17).
    Notify(Option<NotifyChoice>),
    /// `/notify block <nick>` (`true`) / `/notify unblock <nick>`: whether `nick` may wake
    /// this device's notifications through this conversation (SPEC §8.9).
    NotifyBlock { nick: String, block: bool },
    /// `/hook add <name>`: a webhook delivering into this channel (SPEC §8.12).
    HookAdd(String),
    /// `/hook list` (or bare `/hook`): this channel's webhooks.
    HookList,
    /// `/hook link <name>`: the hook link again.
    HookLink(String),
    /// `/hook remove <name>`.
    HookRemove(String),
    /// `/highlight add <word>` (C17).
    HighlightAdd(String),
    /// `/highlight del <word>` (C17).
    HighlightDel(String),
    /// `/highlight [list]` (C17).
    HighlightList,
    /// `/verify <nick>`: mark that I compared their fingerprint (C18).
    Verify(String),
    /// `/unverify <nick>` (C18).
    Unverify(String),
    /// `/why <msgid-prefix>`: the message's path (C21).
    Why(String),
    /// `/privacy [server|network|here]`: what the server / the network / this device knows.
    Privacy(Option<PrivacyTopic>),
    /// `/next`: jump to the next buffer that needs me (Alt-A).
    Next,
    /// `/back`: back to the previous buffer.
    Back,
    // ----- several devices per person (SPEC §3.2) -----
    /// `/device link`: a single-use link that adds another device to my identity here.
    DeviceLink,
    /// `/device add [<link>]`, on the new device; `None` means "read it from the clipboard".
    DeviceAdd(Option<String>),
    /// `/device confirm <code>`, on the linking device: admit the new device that shows
    /// this 6-digit code (spaces and dashes allowed).
    DeviceConfirm(String),
    /// `/device [list]`: my devices on this network.
    DeviceList,
    /// `/device remove <name or fingerprint> [--key <recovery key>]`: take one of my devices
    /// off this network. The key is needed where recovery gating is on (SPEC §3.3).
    DeviceRemove { target: String, key: Option<String> },
    /// `/device name <name>`: what my other devices call this one.
    DeviceName(String),
    /// `/device history [days]`: ask another of my devices for more history (default 30).
    DeviceHistory(u32),
    // ----- account recovery (SPEC §3.3) -----
    /// `/recovery setup`: make the account's recovery key and show it once.
    RecoverySetup,
    /// `/recovery [status]`: whether recovery is set up, and bound on which networks.
    RecoveryStatus,
    /// `/recovery gating on|off [--key <recovery key>]`: whether removing a device takes the key.
    RecoveryGating { on: bool, key: Option<String> },
    /// `/recovery link <nick>`: a recovery link for a member who lost every device.
    RecoveryLink(String),
    /// `/recovery rotate [--key <old recovery key>]`: replace the recovery key.
    RecoveryRotate { key: Option<String> },
    /// `/recovery forget`: drop the recovery key held in memory since it was typed.
    RecoveryForget,
    /// `/recovery skip`: don't suggest setting up a recovery key again on this device.
    RecoverySkip,
}

/// Split a trailing `--key <recovery key>` off `args`. The key is 32 characters in groups
/// of four (with or without hyphens); `--key` must be the last option.
fn split_key(args: &str) -> (String, Option<String>) {
    let a = args.trim();
    match a.rsplit_once("--key") {
        Some((before, key)) => {
            let key = key.trim();
            if key.is_empty() {
                (before.trim().to_string(), Some(String::new()))
            } else {
                (before.trim().to_string(), Some(key.to_string()))
            }
        }
        None => (a.to_string(), None),
    }
}

/// `/notify` levels (core's `NotifyLevel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum NotifyChoice {
    All,
    /// Only what needs me (mentions, highlights, replies to me, followed threads).
    You,
    Quiet,
}

/// `/privacy` topics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum PrivacyTopic {
    /// What the server sees (SPEC §13).
    Server,
    /// What others on the network learn (SPEC §13.1).
    Network,
    /// What this device keeps (SPEC §9).
    Here,
}

/// Command name and usage, for `/help` and error messages.
pub const HELP: &[(&str, &str)] = &[
    ("server", "/server list | move <old url> <new url> [--force]   (servers come with creation and invite links; move: the same server at a new address, e.g. now behind HTTPS; --force: also accept a server too old to check keys by hash, which then sees them)"),
    ("device", "/device link | add [<link>] | confirm <code> | list | remove <name or fingerprint> [--key <recovery key>] | name <name> | history [days]   (one identity on several devices: link a new device from one that's on the network; --key: where your recovery binding asks for it)"),
    ("recovery", "/recovery setup | status | gating on|off [--key <key>] | link <nick> | rotate [--key <old key>] | forget | skip   (a key shown once that takes your identity back if every device is lost or one is stolen)"),
    ("network", "/network create [<creation link>] <name> [nick] | invite [note] | join [<link>] <nick> | recover [<link>] <nick> [--key <recovery key>] | kick <nick> [reason] | list | leave [--key <key>] | pending | cancel <id> | invites | revoke <id>"),
    ("nick", "/nick <nick>"),
    ("avatar", "/avatar <path> | clear   (your picture beside your nick, on every network: PNG, JPEG, GIF or WebP, shrunk to a small square)"),
    ("join", "/join #chan [secret]   (secret: not listed; members invite others; shown as #chan~tag; +s works too)"),
    ("invite", "/invite <nick> [#chan]"),
    ("part", "/part [reason]"),
    ("topic", "/topic [text]"),
    ("rename", "/rename #newname   (listed channels; creator or op)"),
    ("mode", "/mode [invite|open]   (invite: listed, but only members can add people)"),
    ("group", "/group [name]   (file this channel under a sidebar group; creator or op)"),
    ("ungroup", "/ungroup"),
    ("move", "/move up|down   (this channel, or in a network buffer the network, in my sidebar)"),
    ("section", "/section [name] | up | down | rename <name>   (my own sidebar sections; only I see them)"),
    ("layout", "/layout reset   (back to the shared groups in this network)"),
    ("list", "/list"),
    ("names", "/names"),
    ("whois", "/whois <nick>"),
    ("query", "/query <nick>"),
    ("msg", "/msg <nick|#chan> <text>"),
    ("me", "/me <text>"),
    ("reply", "/reply <msgid-prefix> <text>"),
    ("thread", "/thread <msgid-prefix>   (Esc closes the thread view)"),
    ("edit", "/edit <msgid-prefix> <text>"),
    ("react", "/react <msgid-prefix> <emoji>   (again to remove)"),
    ("attach", "/attach <path> [caption]   (share a file, up to 64 MB)"),
    ("save", "/save [msgid-prefix] [path]   (save a shared file; default ~/Downloads; no id: the selected or latest file)"),
    ("open", "/open [msgid-prefix]   (save a shared file, then open it)"),
    ("op", "/op <nick>"),
    ("deop", "/deop <nick>"),
    ("kick", "/kick <nick> [#chan] [reason]"),
    ("search", "/search <text>"),
    ("unread", "/unread <msgid-prefix>"),
    ("buffer", "/buffer <n>   (0 = status; also Alt-0..9, Ctrl-N/P)"),
    ("close", "/close"),
    ("poll", "/poll"),
    ("ids", "/ids   toggle message-id column"),
    ("dev", "/dev [on|off]   dev mode: IDs, epochs, generations, fingerprints"),
    ("catchup", "/catchup   (also Alt-0: everything new, and what needs you)"),
    ("done", "/done [network]   (mark everything read there, followed threads too)"),
    ("follow", "/follow [msgid-prefix]   (new replies count as for you)"),
    ("unfollow", "/unfollow [msgid-prefix]"),
    ("notify", "/notify [all|you|quiet] | block <nick> | unblock <nick>"),
    ("hook", "/hook add <name> | list | link <name> | remove <name>   (webhooks into this channel: give the link to rainshadow-hook, a GitHub Action step or a small service; the server can't read what they post; creator or op in listed channels)"),
    ("highlight", "/highlight [list] | add <word> | del <word>"),
    ("verify", "/verify <nick>   (you compared their fingerprint; only on this device)"),
    ("unverify", "/unverify <nick>"),
    ("why", "/why <msgid-prefix>   (sealed for whom, held where and how long)"),
    ("privacy", "/privacy [server|network|here]"),
    ("next", "/next   (also Alt-A: the next buffer that needs you)"),
    ("back", "/back   (the previous buffer)"),
    ("help", "/help [command]"),
    ("quit", "/quit"),
];

pub fn usage(cmd: &str) -> String {
    HELP.iter()
        .find(|(n, _)| *n == cmd)
        .map(|(_, u)| format!("usage: {u}"))
        .unwrap_or_else(|| format!("unknown command /{cmd} (try /help)"))
}

/// Split off the first whitespace-delimited word.
fn word(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], s[i..].trim_start()),
        None => (s, ""),
    }
}

fn opt(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// Recover an invite link from pasted text: start at `rainshadow://`, drop whitespace and
/// box-drawing characters (pane borders picked up when copying a wrapped line).
pub fn clean_link(s: &str) -> String {
    split_link(s).0
}

/// Split pasted text into the link starting at `rainshadow://` and whatever follows it. A gap
/// with a line break or a box-drawing character is a wrapped line and is dropped; a gap of
/// plain spaces ends the link, so `<link> Day2 vince` doesn't glue the words onto the link.
pub fn split_link(s: &str) -> (String, &str) {
    let is_box = |c: char| ('\u{2500}'..='\u{257F}').contains(&c);
    let start = s.find("rainshadow://").unwrap_or(0);
    let s = &s[start..];
    let mut link = String::new();
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !c.is_whitespace() && !is_box(c) {
            link.push(c);
            continue;
        }
        let mut wrap = c == '\n' || c == '\r' || is_box(c);
        let mut end = s.len();
        while let Some(&(j, d)) = chars.peek() {
            if !d.is_whitespace() && !is_box(d) {
                end = j;
                break;
            }
            wrap |= d == '\n' || d == '\r' || is_box(d);
            chars.next();
        }
        if !wrap && end < s.len() {
            return (link, s[i..].trim_start());
        }
    }
    (link, "")
}

/// Normalize a channel argument: add a leading `#` if missing, lowercase.
pub fn chan_name(s: &str) -> String {
    let s = s.trim().to_lowercase();
    if s.starts_with('#') { s } else { format!("#{s}") }
}

/// Parse an input line. `Err` carries a message for the user (usage text).
pub fn parse(input: &str) -> Result<Command, String> {
    let line = input.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() {
        return Err(String::new());
    }
    let Some(rest) = line.strip_prefix('/') else {
        return Ok(Command::Say(line.to_string()));
    };
    if rest.starts_with('/') {
        return Ok(Command::Say(rest.to_string()));
    }
    let (name, args) = word(rest);
    let name = name.to_lowercase();
    let bad = || Err(usage(&name));
    let cmd = match name.as_str() {
        "server" => match word(args) {
            ("add", _) => {
                return Err("servers aren't added by hand anymore: create a network with a \
                            creation link from the server's owner (/network create <link> \
                            <name>), or join one with an invite link (/network join <link> \
                            <nick>)"
                    .into());
            }
            ("list", "") | ("", "") => Command::ServerList,
            ("move", a) => match word(a) {
                (from, rest) if !from.is_empty() => match word(rest) {
                    (to, "") if !to.is_empty() => Command::ServerMove { from: from.into(), to: to.into(), force: false },
                    (to, "--force") if !to.is_empty() => Command::ServerMove { from: from.into(), to: to.into(), force: true },
                    _ => return bad(),
                },
                _ => return bad(),
            },
            _ => return bad(),
        },
        "network" | "net" => match word(args) {
            ("create", a) => {
                // An optional creation link first (it has no spaces), then the name and an
                // optional nick.
                let (link, rest) = match word(a) {
                    (l, rest) if l.starts_with("rainshadow://") => (Some(clean_link(l)), rest),
                    _ => (None, a),
                };
                match word(rest) {
                    ("", _) => return bad(),
                    (n, nick) if !n.contains("rainshadow://") => Command::NetworkCreate {
                        link,
                        name: n.into(),
                        nick: opt(nick).map(|s| word(&s).0.to_string()),
                    },
                    _ => return bad(),
                }
            }
            ("kick", a) => match word(a) {
                ("", _) => return bad(),
                (nick, reason) => Command::NetworkKick { nick: nick.into(), reason: opt(reason) },
            },
            ("invite", "") => Command::NetworkInvite,
            ("invite", note) => Command::NetworkInviteNote(note.trim().to_string()),
            ("join", a) => {
                // The nick is the last word. Everything before it is the link, which may have
                // been pasted from a wrapped terminal line (spaces, newlines, pane borders).
                let a = a.trim_end();
                let (before, nick) = a.rsplit_once(char::is_whitespace).unwrap_or(("", a));
                if nick.is_empty() || nick.contains("rainshadow://") {
                    return bad();
                }
                let link = if before.trim().is_empty() {
                    None
                } else if before.contains("rainshadow://") {
                    match split_link(before) {
                        (l, "") => Some(l),
                        _ => return bad(),
                    }
                } else {
                    return bad();
                };
                Command::NetworkJoin { link, nick: nick.into() }
            }
            ("recover", a) => {
                let (a, key) = split_key(a);
                if key.as_deref() == Some("") {
                    return bad();
                }
                let a = a.trim_end();
                let (before, nick) = a.rsplit_once(char::is_whitespace).unwrap_or(("", a));
                if nick.is_empty() || nick.contains("rainshadow://") {
                    return bad();
                }
                let link = if before.trim().is_empty() {
                    None
                } else if before.contains("rainshadow://") {
                    match split_link(before) {
                        (l, "") => Some(l),
                        _ => return bad(),
                    }
                } else {
                    return bad();
                };
                Command::NetworkRecover { link, nick: nick.into(), key }
            }
            ("list", "") | ("", "") => Command::NetworkList,
            ("leave", a) | ("part", a) => match split_key(a) {
                (rest, key) if rest.is_empty() && key.as_deref() != Some("") => Command::NetworkLeave { key },
                _ => return bad(),
            },
            ("pending", "") => Command::NetworkPending,
            ("cancel", id) if !id.is_empty() && !id.contains(' ') => Command::NetworkCancel(id.into()),
            ("invites", "") => Command::NetworkInvites,
            ("revoke", id) if !id.is_empty() && !id.contains(' ') => Command::NetworkRevoke(id.into()),
            _ => return bad(),
        },
        "device" | "devices" => match word(args) {
            ("link", "") => Command::DeviceLink,
            ("add", a) => {
                let a = a.trim();
                if a.is_empty() {
                    Command::DeviceAdd(None)
                } else if a.contains("rainshadow://") {
                    Command::DeviceAdd(Some(clean_link(a)))
                } else {
                    return bad();
                }
            }
            ("confirm", c) if !c.trim().is_empty() => Command::DeviceConfirm(c.trim().into()),
            ("list", "") | ("", "") => Command::DeviceList,
            ("remove", a) => match split_key(a) {
                (target, key) if !target.is_empty() && key.as_deref() != Some("") => {
                    Command::DeviceRemove { target, key }
                }
                _ => return bad(),
            },
            ("name", n) if !n.trim().is_empty() => Command::DeviceName(n.trim().into()),
            ("history", "") => Command::DeviceHistory(30),
            ("history", d) => match d.trim().parse::<u32>() {
                Ok(days) if (1..=3650).contains(&days) => Command::DeviceHistory(days),
                _ => return bad(),
            },
            _ => return bad(),
        },
        "recovery" => match word(args) {
            ("setup", "") => Command::RecoverySetup,
            ("status", "") | ("", "") => Command::RecoveryStatus,
            ("forget", "") => Command::RecoveryForget,
            ("skip", "") => Command::RecoverySkip,
            ("link", n) if !n.trim().is_empty() && !n.trim().contains(' ') => Command::RecoveryLink(n.trim().into()),
            ("gating", a) => {
                let (on, key) = split_key(a);
                let on = match on.as_str() {
                    "on" | "yes" => true,
                    "off" | "no" => false,
                    _ => return bad(),
                };
                if key.as_deref() == Some("") {
                    return bad();
                }
                Command::RecoveryGating { on, key }
            }
            ("rotate", a) => match split_key(a) {
                (rest, key) if rest.is_empty() && key.as_deref() != Some("") => Command::RecoveryRotate { key },
                _ => return bad(),
            },
            _ => return bad(),
        },
        "nick" => match word(args) {
            (n, "") if !n.is_empty() => Command::Nick(n.into()),
            _ => return bad(),
        },
        "avatar" => match (args.trim(), path_word(args)) {
            ("clear" | "none", _) => Command::Avatar(None),
            (_, Some((path, ""))) => Command::Avatar(Some(path)),
            _ => return bad(),
        },
        "join" | "j" => match word(args) {
            ("", _) => return bad(),
            (c, "" | "open") => Command::Join { channel: chan_name(c), closed: false },
            (c, "secret" | "+s" | "closed" | "+i") => Command::Join { channel: chan_name(c), closed: true },
            _ => return bad(),
        },
        "invite" => match word(args) {
            ("", _) => return bad(),
            (n, c) => Command::Invite { nick: n.into(), channel: opt(c).map(|c| chan_name(&c)) },
        },
        "part" | "leave" => Command::Part(opt(args)),
        "topic" => Command::Topic(opt(args)),
        "rename" => match word(args) {
            (c, "") if !c.is_empty() => Command::Rename(chan_name(c)),
            _ => return bad(),
        },
        "mode" => match args.trim().to_lowercase().as_str() {
            "" => Command::Mode(None),
            "invite" | "invite-only" => Command::Mode(Some(true)),
            "open" => Command::Mode(Some(false)),
            _ => return bad(),
        },
        "group" => Command::Group(opt(args)),
        "ungroup" => Command::Ungroup,
        "move" => match args.trim() {
            "up" => Command::Move(true),
            "down" => Command::Move(false),
            _ => return bad(),
        },
        "section" => match word(args) {
            ("up", "") => Command::SectionMove(true),
            ("down", "") => Command::SectionMove(false),
            ("rename", to) if !to.trim().is_empty() => Command::SectionRename(to.trim().to_string()),
            ("rename", _) => return bad(),
            _ => Command::Section(opt(args)),
        },
        "layout" => match args.trim() {
            "reset" => Command::LayoutReset,
            _ => return bad(),
        },
        "list" => Command::List,
        "names" => Command::Names,
        "whois" => match word(args) {
            (n, "") if !n.is_empty() => Command::Whois(n.into()),
            _ => return bad(),
        },
        "query" | "q" => match word(args) {
            (n, "") if !n.is_empty() => Command::Query(n.into()),
            _ => return bad(),
        },
        "msg" => match word(args) {
            (t, text) if !t.is_empty() && !text.is_empty() => {
                Command::Msg { target: t.into(), text: text.into() }
            }
            _ => return bad(),
        },
        "me" => match opt(args) {
            Some(t) => Command::Me(t),
            None => return bad(),
        },
        "reply" | "r" => match word(args) {
            (p, text) if p.len() >= 4 && is_hex(p) && !text.is_empty() => {
                Command::Reply { prefix: p.to_lowercase(), text: text.into() }
            }
            _ => return bad(),
        },
        "thread" => match word(args) {
            (p, "") if p.len() >= 4 && is_hex(p) => Command::Thread(p.to_lowercase()),
            _ => return bad(),
        },
        "edit" => match word(args) {
            (p, text) if p.len() >= 4 && is_hex(p) && !text.is_empty() => {
                Command::Edit { prefix: p.to_lowercase(), text: text.into() }
            }
            _ => return bad(),
        },
        "react" => match word(args) {
            (p, e) if p.len() >= 4 && is_hex(p) && !e.is_empty() && !e.contains(' ') => {
                Command::React { prefix: p.to_lowercase(), emoji: e.into() }
            }
            _ => return bad(),
        },
        "attach" | "upload" => match path_word(args) {
            Some((path, caption)) => Command::Attach { path, caption: opt(caption) },
            None => return bad(),
        },
        "save" => match word(args) {
            ("", _) => Command::Save { prefix: None, path: None },
            (p, rest) if p.len() >= 4 && is_hex(p) => {
                let path = match rest.trim() {
                    "" => None,
                    r => match path_word(r) {
                        Some((path, "")) => Some(path),
                        _ => return bad(),
                    },
                };
                Command::Save { prefix: Some(p.to_lowercase()), path }
            }
            // No id, just a path: only if it looks like one, so a mistyped id isn't a file name.
            _ => match path_word(args) {
                Some((path, "")) if path.starts_with(['~', '.', '/']) => {
                    Command::Save { prefix: None, path: Some(path) }
                }
                _ => return bad(),
            },
        },
        "open" => match word(args) {
            ("", _) => Command::Open(None),
            (p, "") if p.len() >= 4 && is_hex(p) => Command::Open(Some(p.to_lowercase())),
            _ => return bad(),
        },
        "op" => match word(args) {
            (n, "") if !n.is_empty() => Command::Op(n.into()),
            _ => return bad(),
        },
        "deop" => match word(args) {
            (n, "") if !n.is_empty() => Command::Deop(n.into()),
            _ => return bad(),
        },
        "buffer" | "b" => match args.trim().parse::<usize>() {
            Ok(n) => Command::Buffer(n),
            _ => return bad(),
        },
        "close" | "wc" => Command::Close,
        "kick" | "k" => match word(args) {
            ("", _) => return bad(),
            (nick, rest) => {
                let (channel, reason) = match word(rest) {
                    (c, r) if c.starts_with('#') => (Some(chan_name(c)), opt(r)),
                    _ => (None, opt(rest)),
                };
                Command::Kick { nick: nick.into(), channel, reason }
            }
        },
        "search" | "find" => match opt(args) {
            Some(q) => Command::Search(q),
            None => return bad(),
        },
        "unread" => match word(args) {
            (p, "") if !p.is_empty() => Command::MarkUnread(p.into()),
            _ => return bad(),
        },
        "poll" => Command::Poll,
        "ids" => Command::Ids,
        "dev" => match args.trim().to_lowercase().as_str() {
            "" => Command::Dev(None),
            "on" => Command::Dev(Some(true)),
            "off" => Command::Dev(Some(false)),
            _ => return bad(),
        },
        "catchup" | "catch-up" => match args.trim() {
            "" => Command::CatchUp,
            _ => return bad(),
        },
        "done" => match word(args) {
            (n, "") => Command::Done(opt(n)),
            _ => return bad(),
        },
        "follow" | "unfollow" => {
            let p = match word(args) {
                ("", _) => None,
                (p, "") if p.len() >= 4 && is_hex(p) => Some(p.to_lowercase()),
                _ => return bad(),
            };
            if name == "follow" { Command::Follow(p) } else { Command::Unfollow(p) }
        }
        "hook" | "hooks" | "webhook" => match word(args) {
            ("", "") | ("list", "") => Command::HookList,
            (a, n) if a.eq_ignore_ascii_case("add") => match word(n) {
                (n, "") if !n.is_empty() => Command::HookAdd(n.into()),
                _ => return bad(),
            },
            (a, n) if a.eq_ignore_ascii_case("link") || a.eq_ignore_ascii_case("url") => match word(n) {
                (n, "") if !n.is_empty() => Command::HookLink(n.into()),
                _ => return bad(),
            },
            (a, n) if a.eq_ignore_ascii_case("remove") || a.eq_ignore_ascii_case("rm") || a.eq_ignore_ascii_case("del") => {
                match word(n) {
                    (n, "") if !n.is_empty() => Command::HookRemove(n.into()),
                    _ => return bad(),
                }
            }
            _ => return bad(),
        },
        "notify" => match word(args) {
            (b, n) if b.eq_ignore_ascii_case("block") || b.eq_ignore_ascii_case("unblock") => match word(n) {
                (n, "") if !n.is_empty() => Command::NotifyBlock { nick: n.into(), block: b.eq_ignore_ascii_case("block") },
                _ => return bad(),
            },
            _ => match args.trim().to_lowercase().as_str() {
                "" => Command::Notify(None),
                "all" => Command::Notify(Some(NotifyChoice::All)),
                "you" | "for-you" | "mentions" => Command::Notify(Some(NotifyChoice::You)),
                "quiet" | "none" => Command::Notify(Some(NotifyChoice::Quiet)),
                _ => return bad(),
            },
        },
        "highlight" | "hl" => match word(args) {
            ("" | "list", "") => Command::HighlightList,
            ("add", w) if !w.trim().is_empty() => Command::HighlightAdd(w.trim().to_string()),
            ("del" | "rm" | "remove", w) if !w.trim().is_empty() => Command::HighlightDel(w.trim().to_string()),
            _ => return bad(),
        },
        "verify" | "unverify" => match word(args) {
            (n, "") if !n.is_empty() => {
                if name == "verify" { Command::Verify(n.into()) } else { Command::Unverify(n.into()) }
            }
            _ => return bad(),
        },
        "why" => match word(args) {
            (p, "") if p.len() >= 4 && is_hex(p) => Command::Why(p.to_lowercase()),
            _ => return bad(),
        },
        "privacy" => match args.trim().to_lowercase().as_str() {
            "" => Command::Privacy(None),
            "server" => Command::Privacy(Some(PrivacyTopic::Server)),
            "network" => Command::Privacy(Some(PrivacyTopic::Network)),
            "here" | "device" | "local" => Command::Privacy(Some(PrivacyTopic::Here)),
            _ => return bad(),
        },
        "next" => match args.trim() {
            "" => Command::Next,
            _ => return bad(),
        },
        "back" => match args.trim() {
            "" => Command::Back,
            _ => return bad(),
        },
        "help" => Command::Help(opt(args).map(|s| s.trim_start_matches('/').to_lowercase())),
        "quit" | "exit" => Command::Quit,
        _ => return Err(usage(&name)),
    };
    Ok(cmd)
}

fn is_hex(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Split off a file path: `"quoted path"`, `'quoted path'`, or a word where `\ ` (or any
/// `\x`) stands for that character. `None` if there is no path or a quote isn't closed.
fn path_word(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    let mut chars = s.char_indices();
    let (_, first) = chars.next()?;
    let mut out = String::new();
    if first == '"' || first == '\'' {
        for (i, c) in chars {
            if c == first {
                return (!out.is_empty()).then(|| (out, s[i + 1..].trim_start()));
            }
            out.push(c);
        }
        return None;
    }
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c.is_whitespace() {
            return Some((out, s[i..].trim_start()));
        } else {
            out.push(c);
        }
    }
    Some((out, ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_and_escaped_slash() {
        assert_eq!(parse("hello there"), Ok(Command::Say("hello there".into())));
        assert_eq!(parse("//etc/hosts"), Ok(Command::Say("/etc/hosts".into())));
        assert!(parse("   ").is_err());
    }

    #[test]
    fn server_and_network() {
        let e = parse("/server add http://127.0.0.1:7878 tok123").unwrap_err();
        assert!(e.contains("creation link"), "{e}");
        assert_eq!(parse("/server list"), Ok(Command::ServerList));
        assert_eq!(
            parse("/server move http://10.0.1.5:7878 https://rs.example.ts.net"),
            Ok(Command::ServerMove { from: "http://10.0.1.5:7878".into(), to: "https://rs.example.ts.net".into(), force: false })
        );
        assert_eq!(
            parse("/server move http://10.0.1.5:7878 https://rs.example.ts.net --force"),
            Ok(Command::ServerMove { from: "http://10.0.1.5:7878".into(), to: "https://rs.example.ts.net".into(), force: true })
        );
        assert!(parse("/server move http://10.0.1.5:7878").is_err());
        assert!(parse("/server move a b c").is_err());
        assert!(parse("/server move a b --force c").is_err());
        assert_eq!(
            parse("/network create jpod"),
            Ok(Command::NetworkCreate { link: None, name: "jpod".into(), nick: None })
        );
        assert_eq!(
            parse("/network create jpod tahlequah"),
            Ok(Command::NetworkCreate { link: None, name: "jpod".into(), nick: Some("tahlequah".into()) })
        );
        assert_eq!(
            parse("/network create rainshadow://h:1/create?v=3&tls=0&t=abc jpod tahlequah"),
            Ok(Command::NetworkCreate {
                link: Some("rainshadow://h:1/create?v=3&tls=0&t=abc".into()),
                name: "jpod".into(),
                nick: Some("tahlequah".into()),
            })
        );
        assert!(parse("/network create rainshadow://h/create?t=a").is_err(), "needs a name");
        assert_eq!(
            parse("/network kick carol spamming the channel"),
            Ok(Command::NetworkKick { nick: "carol".into(), reason: Some("spamming the channel".into()) })
        );
        assert_eq!(parse("/network kick carol"), Ok(Command::NetworkKick { nick: "carol".into(), reason: None }));
        assert!(parse("/network kick").is_err());
        assert_eq!(parse("/dev"), Ok(Command::Dev(None)));
        assert_eq!(parse("/dev on"), Ok(Command::Dev(Some(true))));
        assert_eq!(parse("/dev OFF"), Ok(Command::Dev(Some(false))));
        assert!(parse("/dev maybe").is_err());
        assert_eq!(parse("/network invite"), Ok(Command::NetworkInvite));
        assert_eq!(
            parse("/network join rainshadow://h/x?y blackberry"),
            Ok(Command::NetworkJoin { link: Some("rainshadow://h/x?y".into()), nick: "blackberry".into() })
        );
        assert!(parse("/network join rainshadow://x").is_err());
    }

    #[test]
    fn channels() {
        assert_eq!(
            parse("/join #General"),
            Ok(Command::Join { channel: "#general".into(), closed: false })
        );
        assert_eq!(
            parse("/join #general open"),
            Ok(Command::Join { channel: "#general".into(), closed: false })
        );
        for c in ["/join ops +s", "/join #ops secret", "/j ops secret", "/join ops +i", "/join #ops closed", "/j ops closed"] {
            assert_eq!(parse(c), Ok(Command::Join { channel: "#ops".into(), closed: true }), "{c}");
        }
        assert!(parse("/join #a secret extra").is_err());
        assert!(parse("/join #a closed extra").is_err());
        assert!(parse("/join #a +x").is_err());
        assert_eq!(
            parse("/invite bob #ops"),
            Ok(Command::Invite { nick: "bob".into(), channel: Some("#ops".into()) })
        );
        assert_eq!(parse("/invite bob"), Ok(Command::Invite { nick: "bob".into(), channel: None }));
        assert_eq!(parse("/part"), Ok(Command::Part(None)));
        assert_eq!(parse("/part bye all"), Ok(Command::Part(Some("bye all".into()))));
        assert_eq!(parse("/topic"), Ok(Command::Topic(None)));
        assert_eq!(parse("/topic whistle"), Ok(Command::Topic(Some("whistle".into()))));
    }

    #[test]
    fn channel_management() {
        assert_eq!(parse("/rename Lobby"), Ok(Command::Rename("#lobby".into())));
        assert_eq!(parse("/rename #lobby"), Ok(Command::Rename("#lobby".into())));
        assert!(parse("/rename").is_err());
        assert!(parse("/rename #a #b").is_err());
        assert_eq!(parse("/mode"), Ok(Command::Mode(None)));
        assert_eq!(parse("/mode invite"), Ok(Command::Mode(Some(true))));
        assert_eq!(parse("/mode Invite-Only"), Ok(Command::Mode(Some(true))));
        assert_eq!(parse("/mode open"), Ok(Command::Mode(Some(false))));
        assert!(parse("/mode +i").is_err(), "+i means secret elsewhere (old alias); not a mode here");
        assert_eq!(parse("/group"), Ok(Command::Group(None)));
        assert_eq!(parse("/group  Side projects "), Ok(Command::Group(Some("Side projects".into()))));
        assert_eq!(parse("/ungroup"), Ok(Command::Ungroup));
        assert_eq!(parse("/move up"), Ok(Command::Move(true)));
        assert_eq!(parse("/move down"), Ok(Command::Move(false)));
        assert!(parse("/move sideways").is_err());
        assert_eq!(parse("/section"), Ok(Command::Section(None)));
        assert_eq!(parse("/section  Resident pods "), Ok(Command::Section(Some("Resident pods".into()))));
        assert_eq!(parse("/section up"), Ok(Command::SectionMove(true)));
        assert_eq!(parse("/section rename Orcas"), Ok(Command::SectionRename("Orcas".into())));
        assert!(parse("/section rename").is_err());
        assert_eq!(parse("/layout reset"), Ok(Command::LayoutReset));
        assert!(parse("/layout").is_err());
    }

    #[test]
    fn messages() {
        assert_eq!(
            parse("/msg #general hi all"),
            Ok(Command::Msg { target: "#general".into(), text: "hi all".into() })
        );
        assert_eq!(parse("/me breaches"), Ok(Command::Me("breaches".into())));
        assert!(parse("/me").is_err());
        assert_eq!(
            parse("/reply A1B2c3 sure thing"),
            Ok(Command::Reply { prefix: "a1b2c3".into(), text: "sure thing".into() })
        );
        assert!(parse("/reply abc too short").is_err());
        assert!(parse("/reply zzzz not hex").is_err());
        assert_eq!(parse("/thread a1b2"), Ok(Command::Thread("a1b2".into())));
        assert_eq!(
            parse("/edit a1b2 fixed"),
            Ok(Command::Edit { prefix: "a1b2".into(), text: "fixed".into() })
        );
        assert_eq!(
            parse("/react a1b2 🧑‍🔬"),
            Ok(Command::React { prefix: "a1b2".into(), emoji: "🧑‍🔬".into() })
        );
    }

    #[test]
    fn files() {
        let attach = |p: &str, c: Option<&str>| {
            Ok(Command::Attach { path: p.into(), caption: c.map(Into::into) })
        };
        assert_eq!(parse("/attach ~/a.png"), attach("~/a.png", None));
        assert_eq!(parse("/attach ~/a.png look at this"), attach("~/a.png", Some("look at this")));
        // Dragged into a terminal: spaces escaped. Quoted works too.
        assert_eq!(parse(r"/attach /Users/v/My\ Report.pdf  "), attach("/Users/v/My Report.pdf", None));
        assert_eq!(parse(r#"/attach "My Report.pdf" q3"#), attach("My Report.pdf", Some("q3")));
        assert_eq!(parse("/upload 'a b.txt'"), attach("a b.txt", None));
        assert!(parse("/attach").is_err());
        assert!(parse(r#"/attach "unclosed"#).is_err());
        let save = |p: Option<&str>, path: Option<&str>| {
            Ok(Command::Save { prefix: p.map(Into::into), path: path.map(Into::into) })
        };
        assert_eq!(parse("/save A1B2"), save(Some("a1b2"), None));
        assert_eq!(parse(r"/save a1b2 ~/Desktop/x\ y.pdf"), save(Some("a1b2"), Some("~/Desktop/x y.pdf")));
        assert!(parse("/save a1b2 two words").is_err());
        assert!(parse("/save xyz").is_err());
        // No id: the selected line's file, else the latest one.
        assert_eq!(parse("/save"), save(None, None));
        assert_eq!(parse("/save  "), save(None, None));
        assert_eq!(parse("/save ~/Desktop"), save(None, Some("~/Desktop")));
        assert_eq!(parse(r#"/save "./out dir""#), save(None, Some("./out dir")));
        assert!(parse("/save ~/a b").is_err());
        assert_eq!(parse("/open"), Ok(Command::Open(None)));
        assert_eq!(parse("/open A1B2"), Ok(Command::Open(Some("a1b2".into()))));
        assert!(parse("/open xyz").is_err());
        assert!(parse("/open a1b2 extra").is_err());
    }

    #[test]
    fn clean_link_stops_at_words_after_the_link() {
        let link = "rainshadow://h.ts.net/create?v=3&tls=1&t=vMgX7veZfkevRAv0DJKQgyLhA45bMMQZE8YyDoorA74";
        // A whole `/network create` line pasted into a link field.
        let pasted = format!("/network create {link} Day2 vince");
        assert_eq!(clean_link(&pasted), link);
        assert_eq!(split_link(&pasted), (link.to_string(), "Day2 vince"));
        assert_eq!(clean_link(&format!("  {link}  \n")), link);
        // Wrapped lines still join, with or without pane borders.
        let wrapped = "rainshadow://h.ts.net/create?v=3&tls=1&t=vMgX7veZfkev\n    RAv0DJKQgyLhA45bMMQZE8YyDoorA74";
        assert_eq!(clean_link(wrapped), link);
        assert_eq!(split_link(&format!("{wrapped}\tDay2")), (link.to_string(), "Day2"));
        // Extra words before the nick are an error, not part of the link.
        assert!(parse(&format!("/network join {link} Day2 vince")).is_err());
    }

    #[test]
    fn misc() {
        assert_eq!(parse("/buffer 3"), Ok(Command::Buffer(3)));
        assert_eq!(parse("/buffer 0"), Ok(Command::Buffer(0)), "buffers are numbered from 0 (status)");
        assert!(parse("/buffer -1").is_err());
        assert_eq!(parse("/QUIT"), Ok(Command::Quit));
        assert_eq!(parse("/help /join"), Ok(Command::Help(Some("join".into()))));
        assert_eq!(parse("/op bob"), Ok(Command::Op("bob".into())));
        assert_eq!(parse("/query alice"), Ok(Command::Query("alice".into())));
        assert_eq!(parse("/whois alice"), Ok(Command::Whois("alice".into())));
        let e = parse("/frobnicate").unwrap_err();
        assert!(e.contains("unknown command"), "{e}");
        assert!(parse("/nick").unwrap_err().starts_with("usage: /nick"));
        assert_eq!(parse("/avatar ~/me.png").unwrap(), Command::Avatar(Some("~/me.png".into())));
        assert_eq!(parse("/avatar \"my orca.jpg\"").unwrap(), Command::Avatar(Some("my orca.jpg".into())));
        assert_eq!(parse("/avatar clear").unwrap(), Command::Avatar(None));
        assert!(parse("/avatar").unwrap_err().starts_with("usage: /avatar"));
    }

    #[test]
    fn network_join_recovers_wrapped_link() {
        // Exactly what a terminal copy of the wrapped invite line produces.
        let pasted = "/network join rainshadow://127.0.0.1:7878/join?v=2&tls=0&tok=37c17752942e75d87fe4bb       \u{2502}\n                     \u{2502}                   \u{2502} d055bc45fe&s=rK91ninlvZe0LrKJZ4HImUTBPRZkbS5F-qkVoEvSFsY&fp=Wsb4oH       \u{2502}\n                     \u{2502}                   \u{2502} XKp4LPeECH2HAqDA bob";
        assert_eq!(
            parse(pasted),
            Ok(Command::NetworkJoin {
                link: Some(
                    "rainshadow://127.0.0.1:7878/join?v=2&tls=0&tok=37c17752942e75d87fe4bbd055bc45fe&s=rK91ninlvZe0LrKJZ4HImUTBPRZkbS5F-qkVoEvSFsY&fp=Wsb4oHXKp4LPeECH2HAqDA".into()
                ),
                nick: "bob".into(),
            })
        );
    }

    #[test]
    fn network_join_without_link_uses_clipboard() {
        assert_eq!(parse("/network join bob"), Ok(Command::NetworkJoin { link: None, nick: "bob".into() }));
        assert!(parse("/network join").is_err());
        assert!(parse("/network join notalink bob").is_err());
    }

    #[test]
    fn phase_r_commands() {
        assert_eq!(parse("/network invite"), Ok(Command::NetworkInvite));
        assert_eq!(
            parse("/network invite  Granny from the climbing gym "),
            Ok(Command::NetworkInviteNote("Granny from the climbing gym".into()))
        );
        assert_eq!(parse("/catchup"), Ok(Command::CatchUp));
        assert_eq!(parse("/catch-up"), Ok(Command::CatchUp));
        assert!(parse("/catchup now").is_err());
        assert_eq!(parse("/done"), Ok(Command::Done(None)));
        assert_eq!(parse("/done jpod"), Ok(Command::Done(Some("jpod".into()))));
        assert!(parse("/done a b").is_err());
        assert_eq!(parse("/follow"), Ok(Command::Follow(None)));
        assert_eq!(parse("/follow A1B2c3"), Ok(Command::Follow(Some("a1b2c3".into()))));
        assert_eq!(parse("/unfollow"), Ok(Command::Unfollow(None)));
        assert_eq!(parse("/unfollow a1b2"), Ok(Command::Unfollow(Some("a1b2".into()))));
        assert!(parse("/follow abc").is_err(), "too short");
        assert!(parse("/follow zzzz").is_err(), "not hex");
        assert_eq!(parse("/notify"), Ok(Command::Notify(None)));
        assert_eq!(parse("/notify ALL"), Ok(Command::Notify(Some(NotifyChoice::All))));
        assert_eq!(parse("/notify you"), Ok(Command::Notify(Some(NotifyChoice::You))));
        assert_eq!(parse("/notify quiet"), Ok(Command::Notify(Some(NotifyChoice::Quiet))));
        assert_eq!(parse("/notify block Orca"), Ok(Command::NotifyBlock { nick: "Orca".into(), block: true }));
        assert_eq!(parse("/notify UNBLOCK orca"), Ok(Command::NotifyBlock { nick: "orca".into(), block: false }));
        assert!(parse("/notify block").is_err() && parse("/notify block a b").is_err());
        assert!(parse("/notify loud").is_err());
        assert_eq!(parse("/hook"), Ok(Command::HookList));
        assert_eq!(parse("/hook list"), Ok(Command::HookList));
        assert_eq!(parse("/hook add github-ci"), Ok(Command::HookAdd("github-ci".into())));
        assert_eq!(parse("/hook link github-ci"), Ok(Command::HookLink("github-ci".into())));
        assert_eq!(parse("/hook remove github-ci"), Ok(Command::HookRemove("github-ci".into())));
        assert_eq!(parse("/hooks rm github-ci"), Ok(Command::HookRemove("github-ci".into())));
        assert!(parse("/hook add").is_err() && parse("/hook add a b").is_err() && parse("/hook frob x").is_err());
        assert_eq!(parse("/highlight"), Ok(Command::HighlightList));
        assert_eq!(parse("/highlight list"), Ok(Command::HighlightList));
        assert_eq!(parse("/highlight add Vincent Filby"), Ok(Command::HighlightAdd("Vincent Filby".into())));
        assert_eq!(parse("/hl del orca"), Ok(Command::HighlightDel("orca".into())));
        assert!(parse("/highlight add").is_err());
        assert!(parse("/highlight frob x").is_err());
        assert_eq!(parse("/verify granny"), Ok(Command::Verify("granny".into())));
        assert_eq!(parse("/unverify granny"), Ok(Command::Unverify("granny".into())));
        assert!(parse("/verify").is_err());
        assert!(parse("/verify granny scarlet").is_err());
        assert_eq!(parse("/why A1B2"), Ok(Command::Why("a1b2".into())));
        assert!(parse("/why").is_err());
        assert_eq!(parse("/privacy"), Ok(Command::Privacy(None)));
        assert_eq!(parse("/privacy server"), Ok(Command::Privacy(Some(PrivacyTopic::Server))));
        assert_eq!(parse("/privacy network"), Ok(Command::Privacy(Some(PrivacyTopic::Network))));
        assert_eq!(parse("/privacy here"), Ok(Command::Privacy(Some(PrivacyTopic::Here))));
        assert!(parse("/privacy everything").is_err());
        assert_eq!(parse("/next"), Ok(Command::Next));
        assert_eq!(parse("/back"), Ok(Command::Back));
        assert!(parse("/next 2").is_err());
        assert!(parse("/notify").is_ok() && usage("notify").starts_with("usage: /notify"));
    }

    #[test]
    fn usability_commands() {
        assert_eq!(parse("/network leave"), Ok(Command::NetworkLeave { key: None }));
        assert_eq!(
            parse("/network leave --key ABCD-EFGH"),
            Ok(Command::NetworkLeave { key: Some("ABCD-EFGH".into()) })
        );
        assert!(parse("/network leave --key").is_err());
        assert!(parse("/network leave now").is_err());
        assert_eq!(parse("/device link"), Ok(Command::DeviceLink));
        assert_eq!(parse("/device"), Ok(Command::DeviceList));
        assert_eq!(parse("/devices list"), Ok(Command::DeviceList));
        assert_eq!(parse("/device add"), Ok(Command::DeviceAdd(None)));
        assert_eq!(
            parse("/device add rainshadow://h/device?v=3&s=x"),
            Ok(Command::DeviceAdd(Some("rainshadow://h/device?v=3&s=x".into())))
        );
        assert!(parse("/device add laptop").is_err());
        assert_eq!(
            parse("/device remove 1a2b 3c4d"),
            Ok(Command::DeviceRemove { target: "1a2b 3c4d".into(), key: None })
        );
        assert_eq!(
            parse("/device remove work laptop --key abcd-efgh-1234"),
            Ok(Command::DeviceRemove { target: "work laptop".into(), key: Some("abcd-efgh-1234".into()) })
        );
        assert!(parse("/device remove laptop --key").is_err());
        assert_eq!(parse("/device name work laptop"), Ok(Command::DeviceName("work laptop".into())));
        assert_eq!(parse("/device history"), Ok(Command::DeviceHistory(30)));
        assert_eq!(parse("/device history 90"), Ok(Command::DeviceHistory(90)));
        assert!(parse("/device history forever").is_err());
        assert!(parse("/device remove").is_err());
        // Account recovery (SPEC §3.3).
        assert_eq!(parse("/recovery setup"), Ok(Command::RecoverySetup));
        assert_eq!(parse("/recovery"), Ok(Command::RecoveryStatus));
        assert_eq!(parse("/recovery status"), Ok(Command::RecoveryStatus));
        assert_eq!(parse("/recovery forget"), Ok(Command::RecoveryForget));
        assert_eq!(parse("/recovery skip"), Ok(Command::RecoverySkip));
        assert_eq!(parse("/device confirm 123 456"), Ok(Command::DeviceConfirm("123 456".into())));
        assert!(parse("/device confirm").is_err());
        assert_eq!(parse("/recovery link alice"), Ok(Command::RecoveryLink("alice".into())));
        assert!(parse("/recovery link").is_err());
        assert_eq!(parse("/recovery gating on"), Ok(Command::RecoveryGating { on: true, key: None }));
        assert_eq!(
            parse("/recovery gating off --key ABCD-EFGH"),
            Ok(Command::RecoveryGating { on: false, key: Some("ABCD-EFGH".into()) })
        );
        assert!(parse("/recovery gating maybe").is_err());
        assert_eq!(parse("/recovery rotate"), Ok(Command::RecoveryRotate { key: None }));
        assert_eq!(
            parse("/recovery rotate --key ABCD"),
            Ok(Command::RecoveryRotate { key: Some("ABCD".into()) })
        );
        assert_eq!(
            parse("/network recover rainshadow://h/recover?v=3&s=x alice"),
            Ok(Command::NetworkRecover {
                link: Some("rainshadow://h/recover?v=3&s=x".into()),
                nick: "alice".into(),
                key: None
            })
        );
        assert_eq!(
            parse("/network recover alice --key ABCD-EFGH"),
            Ok(Command::NetworkRecover { link: None, nick: "alice".into(), key: Some("ABCD-EFGH".into()) })
        );
        assert!(parse("/network recover").is_err());
        assert_eq!(parse("/network pending"), Ok(Command::NetworkPending));
        assert_eq!(parse("/network cancel 0a1b2c3d4e5f6a7b"), Ok(Command::NetworkCancel("0a1b2c3d4e5f6a7b".into())));
        assert!(parse("/network cancel").is_err());
        assert_eq!(parse("/network invites"), Ok(Command::NetworkInvites));
        assert_eq!(parse("/network revoke abcd"), Ok(Command::NetworkRevoke("abcd".into())));
        assert!(parse("/network revoke").is_err());
        assert_eq!(
            parse("/kick bob"),
            Ok(Command::Kick { nick: "bob".into(), channel: None, reason: None })
        );
        assert_eq!(
            parse("/kick bob #Ops be nice"),
            Ok(Command::Kick { nick: "bob".into(), channel: Some("#ops".into()), reason: Some("be nice".into()) })
        );
        assert_eq!(
            parse("/kick bob spamming again"),
            Ok(Command::Kick { nick: "bob".into(), channel: None, reason: Some("spamming again".into()) })
        );
        assert!(parse("/kick").is_err());
        assert_eq!(parse("/search  orca moon "), Ok(Command::Search("orca moon".into())));
        assert!(parse("/search").is_err());
        assert_eq!(parse("/unread a1b2"), Ok(Command::MarkUnread("a1b2".into())));
        assert!(parse("/unread").is_err());
    }
}
