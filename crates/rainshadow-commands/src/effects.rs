//! What a command does, who sees it and what the server sees (REDESIGN §11 C19). Shown by the
//! desktop app's command receipt and palette details, and by the TUI's one-line preview and
//! `/help <command>`.
//!
//! Every sentence here is a security claim. It is written against SPEC.md §7.4 (removal,
//! rotation, cascade), §7.5 (network kick), §8 (channels, queries, messages, files) and §13
//! (what the server learns) for client protocol [`PROTOCOL`]; a test fails when the protocol
//! moves on, so the text is reread with the spec. Never call a fingerprint comparison
//! "verified" or "trusted".
//!
//! Text may name the command's arguments as `{nick}`, `{chan}`, `{network}`, `{word}`,
//! `{emoji}`; [`fill`] puts real values in (or neutral words when an argument isn't typed yet).

use serde::Serialize;

/// The client protocol this text describes (`rainshadow_proto::CLIENT_PROTOCOL`).
pub const PROTOCOL: u32 = 3;

/// Whether (and how) a command can be taken back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "how", rename_all = "snake_case")]
pub enum Undo {
    /// Only this device changes; nobody else is told. The text is the inverse.
    Local(&'static str),
    /// Another command puts things back as they were. The text is that command.
    Reversible(&'static str),
    /// Can't be taken back. The text says what remains and what comes closest.
    Irreversible(&'static str),
}

/// A command's consequences, one sentence or two per row.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Effect {
    /// Command words after the slash, as in [`crate::palette::CATALOG`].
    pub name: &'static str,
    /// What happens.
    pub effect: &'static str,
    /// Who sees what (members, the rest of the network).
    pub seen_by: &'static str,
    /// What the person it is about sees, if it is about someone.
    pub person: Option<&'static str>,
    /// What the server sees (SPEC §13).
    pub server_sees: &'static str,
    pub undo: Undo,
}

const NOBODY: &str = "Nobody: this stays on this device.";
const NOTHING: &str = "Nothing.";

const fn e(
    name: &'static str,
    effect: &'static str,
    seen_by: &'static str,
    person: Option<&'static str>,
    server_sees: &'static str,
    undo: Undo,
) -> Effect {
    Effect { name, effect, seen_by, person, server_sees, undo }
}

/// Commands with effect text. Commands not listed here show their signature and usage only.
pub const EFFECTS: &[Effect] = &[
    // ----- membership -----
    e(
        "kick",
        "Removes {nick} from {chan} (network ops, or the creator of an open channel). Nothing said here from now on reaches {nick}.",
        "Everyone in {chan} sees that you removed {nick}; the change itself says who made it. A reason, if you give one, is sent afterwards as an ordinary message, so {nick} doesn't see it.",
        Some("{nick} sees they were removed, and by you. They keep everything they saw before."),
        "A sealed membership change in the channel's mailbox, after which the channel moves to a new mailbox. Not that someone was removed, nor who.",
        Undo::Irreversible("{nick} keeps what they saw. /invite {nick} lets them back in, without what was said meanwhile."),
    ),
    e(
        "invite",
        "Adds {nick} to {chan}: uses one of the single-use join keys they left on the server, and leaves a sealed welcome for them.",
        "Everyone in {chan} sees {nick} join, added by you. Others on the network can tell that {nick} was invited to some channel or query, and when, but not which one or by whom.",
        Some("{nick} gets {chan}, its name and its members. They see what is said from now on, never what was said before."),
        "That one of {nick}'s single-use join keys was used, a sealed membership change in the channel's mailbox and a sealed welcome waiting for {nick}. Not the channel, its name or who sent it.",
        Undo::Irreversible("{nick} keeps what they see while in. /kick {nick} takes them out again (ops or the channel's creator)."),
    ),
    e(
        "part",
        "Leaves {chan}: sends your reason, then asks to be removed; the next member who comes online applies it. You stop receiving {chan} right away.",
        "Everyone in {chan} sees you leave, with your reason. Until your removal is applied (usually seconds) your old membership still counts.",
        None,
        "Two encrypted messages in the channel's mailbox (your reason and the removal request), then you stop polling it.",
        Undo::Reversible("/join {chan} for an open channel, without what was said meanwhile. A secret channel needs a member to /invite you."),
    ),
    e(
        "close",
        "In a direct message: closes it on this device only. In a channel: the same as /part.",
        "Direct message: nobody is told, and the other person can still write to you. Channel: as /part.",
        None,
        "Direct message: nothing, you just stop polling its mailbox. Channel: as /part.",
        Undo::Reversible("/query <nick> opens the direct message again; /join {chan} for an open channel."),
    ),
    e(
        "join",
        "Joins {chan} if it is listed, or creates it if not. With `secret`, always creates a new channel that isn't listed and that only its members can add people to.",
        "Open: everyone on the network sees {chan} in the directory, and its members see you join. Secret: only the people you invite ever learn it exists.",
        None,
        "Joining: a sealed membership change in the channel's mailbox. Creating: a new mailbox, and for an open channel its sealed join details in a spot only network members can find. Never the name.",
        Undo::Reversible("/part"),
    ),
    e(
        "query",
        "Opens a direct message with {nick}: a group of exactly the two of you.",
        "{nick} gets the conversation right away. Others on the network can tell that {nick} was invited to some channel or query, and when, but not by whom.",
        Some("{nick} sees a new direct message from you."),
        "That one of {nick}'s single-use join keys was used, a sealed membership change and a sealed welcome waiting for {nick}. Not that it is a direct message.",
        Undo::Local("/close hides it on this device; {nick} keeps it."),
    ),
    // ----- network membership -----
    e(
        "network invite",
        "Makes a single-use invite link, valid 7 days, and registers its key on the server. While you're online your client lets in the first person who uses it, by itself.",
        "Nobody until it's used; then everyone on the network sees the newcomer join under the nick they chose.",
        Some("Whoever holds the link can ask to join: share it privately, then compare fingerprints with them."),
        "That an invite key was registered for your network, then a join request and the reply in its mailbox. Not who it is for: a note you add stays on this device.",
        Undo::Reversible("/network revoke <id>, while it is unused."),
    ),
    e(
        "network kick",
        "Removes {nick} from the whole network (ops only). The network's keys change, and members' apps take {nick} out of every channel within seconds.",
        "Everyone on the network sees that you removed {nick}; in each channel they were in, \"removing {nick}\" until that finishes. A reason, if you give one, is sent afterwards as chat in the network buffer.",
        Some("{nick}'s client drops the network. They keep what they saw before, and can't read or write anything after."),
        "A sealed membership change in the network's mailbox and a new key for writing to it; the old key stops working after 300 seconds. It never learns who was removed.",
        Undo::Irreversible("Only a new invite brings {nick} back, as a new member with a new key; what was said meanwhile stays out of reach."),
    ),
    e(
        "network leave",
        "Leaves {network} on all your devices: each asks to be removed from every channel, direct message and the network itself, then forgets all of it, history included. If your recovery key gates device removal here, it takes the key and removes your other devices by commit (a stolen device can't make the others leave). To take only one device off, use /device remove.",
        "Everyone sees you leave. Once your removal is applied the network's keys change, so you can't read or write anything new.",
        None,
        "Removal requests in each of your groups' mailboxes, then you stop polling them.",
        Undo::Irreversible("Joining again takes a new invite link from an op, as a new member with a new key."),
    ),
    // ----- several devices per person (SPEC §3.2) -----
    e(
        "device link",
        "Makes a single-use link, valid 30 minutes, that adds another device to you. When a device uses it, both show a 6-digit code; this device lets it in only when you type that code here (/device confirm), then brings it into your channels and direct messages on {network} and sends it the last 7 days of history; then your devices bring it onto every other network you're on, one by one.",
        "Everyone on each network sees that you added a device, with its fingerprint. Your nick and your messages stay the same.",
        Some("The link alone adds nobody: someone who got hold of it still needs you to type their device's code. Paste it only between your own devices, and type only the code your new device shows."),
        "That an invite key was registered for your network, with a 30-minute lifetime (an invite's is 7 days, so it can tell the two apart), then a request, a challenge and the reply in its mailbox, then sealed membership changes in each of your groups. Not whose device it is, and not the code.",
        Undo::Reversible("/device remove <name or fingerprint>, from any of your devices."),
    ),
    e(
        "device add",
        "On a new device: asks your other device (the one that made the link) to add this one as you, and shows a 6-digit code to type there. Once you do, it joins as you, with your nick, then gets your channels, direct messages and recent history, then every other network you're on.",
        "Everyone on each network sees that you added a device, with its fingerprint.",
        None,
        "A request in the link's mailbox, then this device polling the network's mailboxes like any member's.",
        Undo::Reversible("/device remove <name or fingerprint>, from any of your devices."),
    ),
    e(
        "device confirm",
        "Lets in the device waiting on one of your device links that shows this code, as you. Type only the code your own new device shows: a different code means someone else is using your link.",
        "Everyone on each network sees that you added a device, with its fingerprint.",
        None,
        "A sealed membership change in the network's mailbox and the reply in the link's mailbox. Not the code.",
        Undo::Reversible("/device remove <name or fingerprint>, from any of your devices."),
    ),
    e(
        "device remove",
        "Takes one of your devices off {network} and every other network you're on. Each network's keys change, and members' apps take that device out of every channel and direct message within seconds. Where your recovery key gates device removal it is asked for once, and a signed permission goes before the removal. This device: leaves {network} here only.",
        "Everyone on each network sees that you removed a device, with its fingerprint.",
        Some("The removed device drops your networks. It keeps what it saw before, and can't read or write anything after."),
        "A sealed membership change in the network's mailbox and a new key for writing to it; the old key stops working after 300 seconds.",
        Undo::Irreversible("A new /device link adds it back, as a new device with a new key."),
    ),
    // ----- account recovery (SPEC §3.3) -----
    e(
        "recovery setup",
        "Makes your recovery key, 32 characters shown once and kept nowhere, and derives from it an account key whose public half your devices share. On every network you're on, a device of yours publishes a binding: a fresh per-network key, sealed to the account key, that outranks your devices there. From then on only someone typing the recovery key can remove your devices (if gating is on) or bring your identity back after every device is lost.",
        "Everyone on each network sees that you set up recovery (the binding is in the network's log); nothing about the key itself. Bindings on different networks can't be matched to each other.",
        None,
        "A sealed message in each network's mailbox, like any other.",
        Undo::Irreversible("The key can't be unmade, only replaced with /recovery rotate, which needs it. Keep it safe: without it, a lost or stolen device is handled as before (any other device of yours removes it)."),
    ),
    e(
        "recovery status",
        "Shows whether this account has a recovery key, and on which networks it protects your identity (a binding exists) or can't yet (a member runs an older client).",
        "Only you.",
        None,
        "Nothing.",
        Undo::Local("Nothing changes."),
    ),
    e(
        "recovery gating",
        "On: removing one of your devices on {network} (and leaving it with other devices on) asks for your recovery key, so a stolen device can't lock you out. Off: your devices remove each other as before. Changing it where bindings exist re-signs them, which takes the key.",
        "Everyone on each network sees the new binding; the setting itself is readable by members' apps (it is a rule they enforce).",
        None,
        "A sealed message in each network's mailbox.",
        Undo::Reversible("/recovery gating with the other value (with your key)."),
    ),
    e(
        "recovery link",
        "Makes a single-use link, valid 7 days, for {nick}, who lost every device or had one stolen. Only their recovery key can use it: your device checks the signed permission, admits the new device as them and removes every other device they had on {network}, all in one change. Any member can make one.",
        "Everyone sees {nick} come back on a new device and their old devices go. Whoever holds the link learns nothing without the key: it opens only with {nick}'s recovery key.",
        Some("{nick} types their recovery key on the new device and is themselves again: same nick, same place in every channel. Message history isn't recovered."),
        "An invite key registered for the network (7 days), an offer and a request in its mailbox, then a sealed membership change.",
        Undo::Irreversible("Nothing to take back until it is used; then the old devices are gone. The link can be revoked like an invite."),
    ),
    e(
        "recovery rotate",
        "Replaces your recovery key with a new one, shown once. Every network where your identity is bound gets a new binding signed by the old key; your other devices learn the new account key with proof only the old key could make. Needs the old key.",
        "Everyone on each network sees the new bindings.",
        None,
        "A sealed message in each network's mailbox and in your devices' groups.",
        Undo::Irreversible("The old key stops working everywhere the new bindings landed. Rotate again (with the new key) if the new one leaks."),
    ),
    e(
        "recovery skip",
        "Stops suggesting a recovery key when you create or join a network on this device. /recovery setup still works any time.",
        NOBODY,
        None,
        NOTHING,
        Undo::Local("/recovery setup"),
    ),
    e(
        "network recover",
        "On a new device: takes back the identity in a recovery link with your recovery key. The device that made the link admits this one as you and removes every other device you had on the network, in one change; gating turns on for you there. Then you're yourself again: same nick, same channels. Other networks you were on each take their own recovery link; the key you typed is kept in memory for a few minutes so you type it once.",
        "Everyone on the network sees you come back on a new device and your old devices go.",
        None,
        "A request in the link's mailbox, then this device polling the network's mailboxes like any member's.",
        Undo::Irreversible("Your old devices are off the network for good; link them again as new devices if you still have them."),
    ),
    e(
        "device history",
        "Asks your other devices on {network} for the history they have from the last few days; whichever is open answers first, sealed for your devices only, and it is merged into this device's. Notices here say how it goes.",
        "Only your devices.",
        None,
        "A message in your devices' group mailbox, then a burst of sealed chunks the other device uploads and this one downloads, like a shared file.",
        Undo::Local("Nothing to undo: the merged lines stay in this device's history."),
    ),
    // ----- channel settings -----
    e(
        "mode",
        "/mode invite keeps {chan} listed but stops self-joins (members add people with /invite); /mode open lets anyone on the network join again. Creator or op.",
        "Everyone on the network sees the mode in the directory.",
        None,
        "An encrypted message in the network's mailbox; then, for invite, a sealed membership change in the channel's, or, for open, the channel's sealed join details published again. Not the mode.",
        Undo::Reversible("/mode open, or /mode invite"),
    ),
    e(
        "topic",
        "Sets the topic of this channel or direct message.",
        "Everyone in it. In a listed channel you created, the network's directory shows it too.",
        None,
        "An encrypted message in the mailbox. Never the topic.",
        Undo::Reversible("/topic <the previous text> (it is in the history)."),
    ),
    e(
        "nick",
        "Changes your nick on {network} (one nick per network).",
        "Everyone on the network sees the change. If someone claimed the nick first, you show as nick~abcd.",
        None,
        "An encrypted message in the network's mailbox. Never a nick.",
        Undo::Reversible("/nick <your old nick>"),
    ),
    e(
        "rename",
        "Renames {chan} for everyone (listed channels; creator or op). Members and history stay; secret channels can't be renamed.",
        "Everyone on the network sees the new name in the directory.",
        None,
        "An encrypted message in the network's mailbox. Never a name.",
        Undo::Reversible("/rename <the old name>, if it is still free."),
    ),
    e(
        "group",
        "Files {chan} under a sidebar group, for everyone on the network (creator or op).",
        "Everyone on the network sees {chan} under that group.",
        None,
        "An encrypted message in the network's mailbox.",
        Undo::Reversible("/ungroup"),
    ),
    e(
        "ungroup",
        "Takes {chan} out of its sidebar group, for everyone on the network (creator or op).",
        "Everyone on the network.",
        None,
        "An encrypted message in the network's mailbox.",
        Undo::Reversible("/group <the old group>"),
    ),
    e(
        "op",
        "Makes {nick} a network op: they can invite people to the network, remove anyone from it or from channels, and manage every listed channel.",
        "Everyone on the network sees that you gave {nick} op.",
        Some("{nick} can now also take op away from you."),
        "An encrypted message in the network's mailbox.",
        Undo::Reversible("/deop {nick}"),
    ),
    e(
        "deop",
        "Takes network op away from {nick}.",
        "Everyone on the network sees it.",
        None,
        "An encrypted message in the network's mailbox.",
        Undo::Reversible("/op {nick}"),
    ),
    // ----- messages -----
    e(
        "edit",
        "Replaces the text of your message.",
        "Everyone in this conversation sees the new text, marked (edited).",
        None,
        "An encrypted message in the mailbox.",
        Undo::Irreversible("Everyone who received the original still has it. Editing again changes the text, not their copies."),
    ),
    e(
        "react",
        "Adds {emoji} to that message, or takes it off if you had.",
        "Everyone in this conversation sees it, with your nick.",
        None,
        "An encrypted message in the mailbox.",
        Undo::Reversible("the same /react again."),
    ),
    e(
        "attach",
        "Shares a file of up to 64 MB: encrypts it in chunks under a fresh key, uploads them, then posts the message that holds the key.",
        "Members of this conversation can open it. Others on the network can't find it.",
        None,
        "A burst of equal-sized blobs from you, so roughly how big it is, and who downloads them and when. Never the name, type or content. It keeps them for its retention time (14 days by default).",
        Undo::Irreversible("There is no unsend: whoever opened it keeps it."),
    ),
    // ----- local only -----
    e(
        "follow",
        "Follows the thread: new replies count as for you until you read the thread.",
        NOBODY,
        None,
        NOTHING,
        Undo::Local("/unfollow"),
    ),
    e(
        "unfollow",
        "Stops following the thread, and stops following it again by itself.",
        NOBODY,
        None,
        NOTHING,
        Undo::Local("/follow"),
    ),
    e(
        "notify",
        "Sets how loud this buffer is: all, you (only what needs you), or quiet. With block, that person's devices can no longer wake yours through this conversation.",
        "Nobody is told. If this device gets push notifications, the others here see it hand out a fresh wake permission (quiet: none; block: one without that person).",
        None,
        "Nothing. The push relay is told to stop honouring the old wake permission.",
        Undo::Local("/notify all, /notify unblock <nick>"),
    ),
    e(
        "highlight",
        "Lines on this network containing {word} count as mentioning you.",
        NOBODY,
        None,
        NOTHING,
        Undo::Local("/highlight del with the same word"),
    ),
    e(
        "verify",
        "Marks that you compared {nick}'s fingerprint with them, out of band. If their key ever changes, you'll be told.",
        NOBODY,
        Some("{nick} isn't told."),
        NOTHING,
        Undo::Local("/unverify {nick}"),
    ),
    e(
        "unverify",
        "Forgets that you compared {nick}'s fingerprint.",
        NOBODY,
        None,
        NOTHING,
        Undo::Local("/verify {nick}"),
    ),
    e(
        "done",
        "Marks everything read on {network} (or everywhere), followed threads included.",
        NOBODY,
        None,
        NOTHING,
        Undo::Local("/unread <msgid> in a buffer"),
    ),
    e(
        "unread",
        "Marks that message and everything after it unread.",
        NOBODY,
        None,
        NOTHING,
        Undo::Local("reading the buffer again"),
    ),
];

/// The effect text of a command (`kick`, `network kick`, …), if it has any.
pub fn effect(name: &str) -> Option<&'static Effect> {
    let name = name.trim().trim_start_matches('/').to_lowercase();
    EFFECTS.iter().find(|e| e.name == name)
}

/// Neutral words for arguments not typed yet.
const DEFAULTS: &[(&str, &str)] = &[
    ("nick", "this person"),
    ("chan", "this channel"),
    ("network", "this network"),
    ("word", "the word"),
    ("emoji", "the emoji"),
];

/// Put argument values into `text`: `vars` first, then neutral defaults (a sentence that
/// starts with a default gets a capital).
pub fn fill(text: &str, vars: &[(&str, &str)]) -> String {
    let mut out = text.to_string();
    for (k, v) in vars.iter().chain(DEFAULTS) {
        let key = format!("{{{k}}}");
        if DEFAULTS.iter().any(|(d, w)| d == k && w == v) {
            out = capitalize_at_sentence_starts(&out, &key, v);
        }
        out = out.replace(&key, v);
    }
    out
}

fn capitalize_at_sentence_starts(text: &str, key: &str, word: &str) -> String {
    let mut cap = word.to_string();
    if let Some(f) = cap.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    let mut out = text.to_string();
    if out.starts_with(key) {
        out = format!("{cap}{}", &out[key.len()..]);
    }
    for sep in [". ", ": "] {
        out = out.replace(&format!("{sep}{key}"), &format!("{sep}{cap}"));
    }
    out
}

impl Undo {
    /// One line: "undo: …" / "can't be undone: …" / "only on this device; undo: …".
    pub fn line(&self) -> String {
        match self {
            Undo::Local(how) => format!("only on this device; undo: {how}"),
            Undo::Reversible(how) => format!("undo: {how}"),
            Undo::Irreversible(why) => format!("can't be undone: {why}"),
        }
    }
}

impl Effect {
    /// The TUI's dim preview above the input line: what happens, one line.
    pub fn preview(&self, vars: &[(&str, &str)]) -> String {
        fill(self.effect, vars)
    }

    /// The rows of the receipt / `/help <command>`, labelled.
    pub fn rows(&self, vars: &[(&str, &str)]) -> Vec<(&'static str, String)> {
        let mut rows = vec![("what happens", fill(self.effect, vars)), ("who sees what", fill(self.seen_by, vars))];
        if let Some(p) = self.person {
            rows.push(("the person affected", fill(p, vars)));
        }
        rows.push(("what the server sees", fill(self.server_sees, vars)));
        rows.push(("undo", fill(&self.undo.line(), vars)));
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every effect is for a real command, once, and fully filled.
    #[test]
    fn effects_name_real_commands() {
        for (i, e) in EFFECTS.iter().enumerate() {
            let first = e.name.split(' ').next().unwrap();
            assert!(crate::HELP.iter().any(|(n, _)| *n == first), "{}", e.name);
            assert!(EFFECTS[..i].iter().all(|x| x.name != e.name), "duplicate {}", e.name);
            for (_, row) in e.rows(&[]) {
                assert!(!row.contains('{') && !row.contains('}'), "{}: unfilled {row}", e.name);
                assert!(!row.to_lowercase().contains("verified") && !row.to_lowercase().contains("trusted"), "{}: {row}", e.name);
            }
        }
        for must in [
            "kick", "invite", "part", "close", "network leave", "network kick", "mode", "topic", "nick", "group", "react",
            "edit",
        ] {
            assert!(effect(must).is_some(), "{must} needs effect text");
        }
        assert_eq!(effect("/Network Kick").unwrap().name, "network kick");
        assert!(effect("me").is_none(), "signature only");
    }

    #[test]
    fn fill_uses_values_then_neutral_words() {
        let k = effect("kick").unwrap();
        assert!(k.preview(&[("nick", "scarlet"), ("chan", "#offshore~n7edv4")]).starts_with("Removes scarlet from #offshore~n7edv4"));
        assert!(k.preview(&[]).starts_with("Removes this person from this channel"));
        assert!(effect("query").unwrap().rows(&[])[1].1.starts_with("This person gets"), "sentence starts get a capital");
        assert_eq!(Undo::Reversible("/deop granny").line(), "undo: /deop granny");
    }

    /// The text is written against SPEC for protocol 3; a protocol bump must reread it.
    #[test]
    fn text_matches_the_protocol_it_describes() {
        assert_eq!(
            PROTOCOL,
            rainshadow_proto::CLIENT_PROTOCOL,
            "the protocol changed: reread SPEC §7.4/§7.5/§8/§13 and update effects.rs, then PROTOCOL"
        );
    }

    /// Snapshot of every row (`UPDATE_SNAPSHOTS=1 cargo test -p rainshadow-commands` to
    /// rewrite after a deliberate change; review the diff like any security claim).
    #[test]
    fn snapshot() {
        let mut out = String::new();
        for e in EFFECTS {
            out.push_str(&format!("/{}\n", e.name));
            for (label, row) in e.rows(&[]) {
                out.push_str(&format!("  {label}: {row}\n"));
            }
        }
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/effects.snap");
        if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
            std::fs::write(path, &out).unwrap();
        }
        let want = std::fs::read_to_string(path).expect("effects.snap missing: run with UPDATE_SNAPSHOTS=1");
        assert_eq!(out, want, "effect text changed: rerun with UPDATE_SNAPSHOTS=1 and review the diff");
    }
}
