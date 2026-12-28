//! Trust copy: who can see what (`/privacy`), a message's path (`/why`) and the invite steps
//! (`/network invite`). One place, keyed to the protocol version it describes (SPEC §13), so
//! a protocol bump fails a test here until someone re-reads it. Plain words, never a symbol
//! alone (yes / partly / no).

use rainshadow_core::SealedFor;

/// The client protocol this text was checked against (`rainshadow_proto::CLIENT_PROTOCOL`).
pub const CHECKED_AGAINST: u32 = 3;

/// What kind of buffer `/privacy here` describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    InviteOnly,
    Secret,
    Direct,
    /// The network buffer.
    Network,
}

/// `/privacy server`: what the server never sees and what it can (SPEC §13).
pub fn server(host: &str, ttl_days: u64) -> Vec<String> {
    vec![
        format!("what {host} sees (SPEC §13, client protocol {CHECKED_AGAINST})"),
        "  it never sees: names of networks or channels, nicks, topics, member lists, who sent what,".into(),
        "    or anything said or shared. Messages and files are sealed before they leave this machine.".into(),
        "  it can see:".into(),
        "    that a mailbox exists, how many entries it holds, their rough sizes and when they were written;".into(),
        "    which mailboxes your device polls, from which IP address, every 2 seconds. Devices that poll".into(),
        "      the same mailbox share a group, so it can work out who is with whom, without names;".into(),
        "    a shared file's rough size, which network it belongs to, who uploaded it and who fetched it;".into(),
        "    that a network exists and when it was last written to.".into(),
        format!("  it keeps sealed messages {ttl_days} days, then deletes them."),
        "  the operator promises not to log IP addresses or per-write network IDs. That last line is".into(),
        "    their word, not math.".into(),
    ]
}

/// `/privacy network`: what other members of the network can learn (SPEC §13.1).
pub fn network(name: &str) -> Vec<String> {
    vec![
        format!("what others on {name} can learn (SPEC §13.1)"),
        "  open channels are public on the network: their names, topics and who joins are visible to".into(),
        "    every member, and any member can join and read from then on.".into(),
        "  secret channels and direct messages: another member can tell that someone was added to".into(),
        "    some group, when, and roughly how big it is (2–3, 4–7, 8–15 people).".into(),
        "    They can't tell its name, whether it's a channel or a DM, who is in it, or what is said.".into(),
        "  someone removed from a secret channel keeps what they saw while in it, and reads nothing after.".into(),
    ]
}

/// `/privacy here`: the who-sees-what matrix for one buffer, in sentences.
pub fn here(kind: Kind, title: &str, net: &str, readers: &[String]) -> Vec<String> {
    let n = readers.len();
    let who = if n <= 6 { readers.join(", ") } else { format!("{n} people") };
    let mut v = vec![format!("who sees what in {title}")];
    let row = |v: &mut Vec<String>, who: &str, exists: &str, members: &str, messages: &str| {
        v.push(format!("  {who:<16} that it exists: {exists:<7} who is in it: {members:<7} messages and files: {messages}"));
    };
    match kind {
        Kind::Open | Kind::InviteOnly => {
            row(&mut v, "members", "yes", "yes", "yes");
            let join = if kind == Kind::Open { "yes, from when they join" } else { "no, unless someone invites them" };
            row(&mut v, &format!("rest of {net}"), "yes", "yes", join);
            row(&mut v, "earlier members", "yes", "partly", "what they saw while in it");
            row(&mut v, "the server", "no", "no", "no");
            v.push(format!("  sealed for {who} (and you)"));
            if kind == Kind::Open {
                v.push(format!("  anyone on {net} can join and read from then on; earlier history is not shared"));
            } else {
                v.push(format!("  listed on {net}, but only members can add people (/invite)"));
            }
        }
        Kind::Secret => {
            row(&mut v, "members", "yes", "yes", "yes");
            row(&mut v, &format!("rest of {net}"), "no", "no", "no");
            row(&mut v, "earlier members", "yes", "partly", "what they saw while in it");
            row(&mut v, "the server", "no", "no", "no");
            v.push(format!("  sealed for {who} (and you)"));
            v.push(format!("  nobody else on {net} knows {title} exists; its tag tells it apart from any other channel of that name"));
        }
        Kind::Direct => {
            row(&mut v, "the two of you", "yes", "yes", "yes");
            row(&mut v, &format!("rest of {net}"), "partly", "no", "no");
            row(&mut v, "the server", "no", "no", "no");
            v.push("  others on the network can tell that someone was added to some small group, not that it's a DM".into());
        }
        Kind::Network => {
            v.push(format!("  {net}'s members see its open channels and who is in them; /privacy network says more"));
        }
    }
    v.push("  this machine keeps history until you leave; other people's devices keep it as long as they like".into());
    v.push("  /privacy server shows what the server sees".into());
    v
}

/// `/privacy here`: what this machine keeps (SPEC §9.1).
pub fn this_machine(encrypted: bool, dir: &str) -> Vec<String> {
    let at_rest = if encrypted {
        "  encrypted at rest with your passcode: without it the files are noise".to_string()
    } else {
        "  not encrypted at rest: anyone who can read your files can read your history (rainshadow --encrypt sets a passcode)".to_string()
    };
    vec![
        "what this machine keeps (SPEC §9.1)".into(),
        format!("  your history, keys and settings, in {dir}, until you leave a network"),
        at_rest,
        "  backups (Time Machine and the like) copy those files as they are on disk".into(),
        "  read positions, follows, notify levels, highlight words, compared marks and invite notes stay here; nobody is told".into(),
        "  other people's devices keep what they received for as long as they like".into(),
    ]
}

/// `/why <msgid>`. `sealed_for` names everyone but me (already made one-line). Sealed for
/// the people in here at the time, always; who they were is a record, a labelled guess or
/// unknown, never today's members passed off as then's.
pub fn why(mine: bool, sealed_for: &SealedFor, host: &str, ttl_days: u64, sealed_at: Option<&str>, until: &str) -> Vec<String> {
    let mut v = vec![];
    if mine {
        let at = sealed_at.map(|t| format!(" at {t}")).unwrap_or_default();
        v.push(format!("  sealed{at} for the people in here at the time: only their devices can open it"));
    } else {
        v.push("  sealed by its sender for the people in here at the time: only their devices can open it".into());
    }
    let who = |names: &[String]| {
        if names.is_empty() {
            "you".to_string()
        } else if names.len() <= 6 {
            format!("{} and you", names.join(", "))
        } else {
            format!("{} people and you", names.len())
        }
    };
    match sealed_for {
        SealedFor::Recorded(names) => v.push(format!("  who: {} (recorded on this device at the time)", who(names))),
        SealedFor::Estimated { names, changes } => {
            let how = match changes {
                0 => "today's members, as this history shows nobody joining or leaving since".to_string(),
                1 => "today's members with the one join or leave since undone".to_string(),
                n => format!("today's members with the {n} joins and leaves since undone"),
            };
            v.push(format!(
                "  who, probably: {}. Not recorded on this device; that's {how}, so it's wrong if this history is missing any",
                who(names)
            ));
        }
        SealedFor::Unknown => v.push(
            "  who: unknown. Not recorded on this device, and its history can't account for every join and leave since".into(),
        ),
        SealedFor::NotSealed => {}
    }
    v.push(format!("  sent to {host}, which keeps the sealed copy {ttl_days} days (until {until}); the server sees a sealed blob, its size and time"));
    v.push("  read? rainshadow can't know who read it, and doesn't try".into());
    v
}

/// The five steps of bringing someone in, with `current` (0-based) marked.
pub fn invite_steps(current: usize) -> Vec<String> {
    const STEPS: [&str; 5] = [
        "make a single-use link (done: it's on your clipboard / below)",
        "send it to them privately",
        "they run /network join <link> <nick>; their request waits on the server",
        "your client admits them when it next runs; keep it running",
        "compare fingerprints out loud: both show up here when they're in (then /verify <nick>)",
    ];
    STEPS
        .iter()
        .enumerate()
        .map(|(i, s)| format!("  {} {}. {s}", if i == current { "→" } else { " " }, i + 1))
        .collect()
}

/// A fingerprint in groups of four that never wrap mid-group: `ab12 cd34 …`.
pub fn fp_groups(hex: &str) -> String {
    let clean: String = hex.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    clean.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("\u{a0}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trust copy is checked against one protocol version. When the protocol moves, re-read
    /// SPEC §13 / §13.1 and this module, then bump `CHECKED_AGAINST`.
    #[test]
    fn copy_matches_the_protocol_version() {
        assert_eq!(CHECKED_AGAINST, rainshadow_proto::CLIENT_PROTOCOL);
    }

    #[test]
    fn words_not_symbols() {
        let h = here(Kind::Secret, "#offshore~n7edv4", "jpod", &["blackberry".into()]);
        assert!(h.iter().any(|l| l.contains("nobody else on jpod knows #offshore~n7edv4 exists")));
        assert!(h.iter().all(|l| !l.contains('●')));
        let s = server("mini:7878", 14);
        assert!(s.iter().any(|l| l.contains("who is with whom")));
        assert!(s.iter().any(|l| l.contains("14 days")));
        let w = why(true, &SealedFor::Recorded(vec!["blackberry".into(), "ruffles".into()]), "mini:7878", 14, None, "23 Dec");
        assert!(w[0].contains("sealed for the people in here at the time"));
        assert!(w[1].contains("who: blackberry, ruffles and you (recorded"));
        assert!(w.iter().any(|l| l.contains("can't know who read it")));
        let g = why(false, &SealedFor::Estimated { names: vec!["granny".into()], changes: 2 }, "mini:7878", 14, None, "23 Dec");
        assert!(g[1].starts_with("  who, probably: granny and you."), "{g:?}");
        assert!(g[1].contains("2 joins and leaves since undone"));
        let u = why(false, &SealedFor::Unknown, "mini:7878", 14, None, "23 Dec");
        assert!(u[1].contains("who: unknown"));
        assert!(!u.iter().any(|l| l.contains("granny")));
        assert_eq!(fp_groups("ab12cd34ef"), "ab12\u{a0}cd34\u{a0}ef");
        assert!(invite_steps(1)[1].starts_with("  → 2."));
    }
}
