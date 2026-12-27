//! The command palette's shared parts: what commands it offers and how it ranks matches.
//! The TUI (Ctrl-K) and the desktop app (⌘K) both use these. The app gets [`CATALOG`] as
//! generated JSON and checks its port of [`fuzzy_score`] against generated cases.

use serde::Serialize;

/// How the palette runs a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Args {
    /// No arguments: Enter runs it.
    None,
    /// Optional arguments: Enter puts `/name ` in the input line to finish.
    Optional,
    /// Required arguments: Enter puts `/name ` in the input line to finish.
    Required,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct CmdInfo {
    /// Command words after the slash, e.g. `network invite`.
    pub name: &'static str,
    pub usage: &'static str,
    /// What it does, one short line.
    pub what: &'static str,
    pub args: Args,
}

const fn c(name: &'static str, usage: &'static str, what: &'static str, args: Args) -> CmdInfo {
    CmdInfo { name, usage, what, args }
}

/// Slash commands every client supports, in the order the palette lists them.
/// Client-only commands (the TUI's `/set`, `/retry`, …) are added by that client.
pub const CATALOG: &[CmdInfo] = &[
    c("join", "/join #chan [secret]", "join or create a channel (secret = not listed, invite only, shown as #chan~tag)", Args::Required),
    c("query", "/query <nick>", "open a direct message", Args::Required),
    c("msg", "/msg <nick|#chan> <text>", "send one message without switching", Args::Required),
    c("me", "/me <text>", "action line", Args::Required),
    c("search", "/search <text>", "search local history", Args::Required),
    c("topic", "/topic [text]", "show or set the channel topic", Args::Optional),
    c("names", "/names", "who's in this channel", Args::None),
    c("rename", "/rename #newname", "rename this channel (creator or op)", Args::Required),
    c("mode", "/mode [invite|open]", "show or set who can join this channel", Args::Optional),
    c("group", "/group [name]", "file this channel under a sidebar group", Args::Optional),
    c("ungroup", "/ungroup", "take this channel out of its group", Args::None),
    c("whois", "/whois <nick>", "fingerprint and op status", Args::Required),
    c("list", "/list", "the network's channel directory", Args::None),
    c("invite", "/invite <nick> [#chan]", "add a network member to a channel", Args::Required),
    c("part", "/part [reason]", "leave this channel", Args::Optional),
    c("close", "/close", "close this DM, or leave this channel", Args::None),
    c("nick", "/nick <nick>", "change your nick on this network", Args::Required),
    c("avatar", "/avatar <path> | clear", "your picture beside your nick", Args::Required),
    c("reply", "/reply <msgid> <text>", "reply in a thread", Args::Required),
    c("thread", "/thread <msgid>", "open a thread", Args::Required),
    c("edit", "/edit <msgid> <text>", "edit your own message", Args::Required),
    c("react", "/react <msgid> <emoji>", "toggle a reaction", Args::Required),
    c("attach", "/attach <path> [caption]", "share a file (up to 64 MB)", Args::Required),
    c("save", "/save [msgid] [path]", "save a shared file (default ~/Downloads)", Args::Optional),
    c("open", "/open [msgid]", "save a shared file, then open it", Args::Optional),
    c("unread", "/unread <msgid>", "mark unread from that message on", Args::Required),
    c("op", "/op <nick>", "grant network op", Args::Required),
    c("deop", "/deop <nick>", "drop network op", Args::Required),
    c("kick", "/kick <nick> [#chan] [reason]", "remove someone from a channel", Args::Required),
    c("network invite", "/network invite", "make a single-use invite link", Args::None),
    c("network create", "/network create <creation link> <name> [nick]", "start a new network with a creation link from a server's owner", Args::Required),
    c("network join", "/network join [<link>] <nick>", "join a network from an invite link", Args::Required),
    c("network list", "/network list", "networks you're on", Args::None),
    c("network invites", "/network invites", "invite links you made", Args::None),
    c("network revoke", "/network revoke <id>", "stop an unused invite link", Args::Required),
    c("network pending", "/network pending", "joins waiting for an inviter", Args::None),
    c("network cancel", "/network cancel <id>", "stop waiting on a join", Args::Required),
    c("network kick", "/network kick <nick> [reason]", "remove someone from the whole network (ops)", Args::Required),
    c("network leave", "/network leave", "leave this network on all your devices (asks to confirm; your recovery key if gating is on)", Args::None),
    c("network recover", "/network recover [<link>] <nick>", "on a new device: take your identity back with a recovery link and your recovery key", Args::Required),
    c("device link", "/device link", "make a link that adds another device to you, on every network", Args::None),
    c("device add", "/device add [<link>]", "on a new device: become you, from a device link", Args::Optional),
    c("device confirm", "/device confirm <code>", "let in the new device that shows this code", Args::Required),
    c("device list", "/device list", "your devices on this network", Args::None),
    c("device remove", "/device remove <name or fingerprint>", "take a lost or old device off this network (your recovery key if gating is on)", Args::Required),
    c("device name", "/device name <name>", "what your other devices call this one", Args::Required),
    c("device history", "/device history [days]", "fetch older history from your other devices", Args::Optional),
    c("recovery setup", "/recovery setup", "make your recovery key: shown once, write it down; it takes your identity back if your devices are lost or stolen", Args::None),
    c("recovery status", "/recovery status", "is recovery set up, and on which networks it protects you", Args::None),
    c("recovery gating", "/recovery gating on|off", "whether removing one of your devices asks for the recovery key", Args::Required),
    c("recovery link", "/recovery link <nick>", "a link for someone who lost every device, to come back as themselves", Args::Required),
    c("recovery rotate", "/recovery rotate", "replace your recovery key (needs the old one)", Args::None),
    c("recovery skip", "/recovery skip", "stop suggesting a recovery key on this device", Args::None),
    c("recovery forget", "/recovery forget", "forget the recovery key this app kept in memory since you typed it", Args::None),
    c("server list", "/server list", "servers you use", Args::None),
    c("catchup", "/catchup", "everything new, and what needs you", Args::None),
    c("next", "/next", "jump to the next buffer that needs you", Args::None),
    c("back", "/back", "back to the previous buffer", Args::None),
    c("done", "/done [network]", "mark everything read on this network", Args::Optional),
    c("follow", "/follow [msgid]", "follow a thread: new replies count as for you", Args::Optional),
    c("unfollow", "/unfollow [msgid]", "stop following a thread", Args::Optional),
    c("notify", "/notify [all|you|quiet] | block <nick> | unblock <nick>", "how loud this buffer is, and who may wake you here", Args::Optional),
    c("hook add", "/hook add <name>", "make a webhook that posts into this channel; its link goes to rainshadow-hook", Args::Required),
    c("hook list", "/hook list", "this channel's webhooks", Args::None),
    c("hook link", "/hook link <name>", "a webhook's link again (only where it was made)", Args::Required),
    c("hook remove", "/hook remove <name>", "revoke a webhook: its link stops working", Args::Required),
    c("highlight","/highlight [list] | add <word> | del <word>", "words that count as mentioning you", Args::Optional),
    c("verify", "/verify <nick>", "mark that you compared their fingerprint (this device only)", Args::Required),
    c("unverify", "/unverify <nick>", "forget a fingerprint comparison", Args::Required),
    c("why", "/why <msgid>", "where a message went: sealed for whom, held where", Args::Required),
    c("privacy", "/privacy [server|network|here]", "what the server, the network and this device know", Args::Optional),
    c("ids", "/ids", "toggle the message-id column", Args::None),
    c("dev", "/dev [on|off]", "dev mode: IDs, epochs, generations, fingerprints", Args::Optional),
    c("poll", "/poll", "check the server for new messages now", Args::None),
    c("help", "/help [command]", "commands and keys", Args::Optional),
    c("quit", "/quit", "exit", Args::None),
];

/// Fuzzy subsequence score: `None` if `query` (whitespace ignored) isn't a subsequence of
/// `target`, case-insensitively; otherwise higher is better. Prefix matches, consecutive
/// runs and matches right after a word boundary (space `#` `.` `_` `-`) score more; shorter
/// targets win ties.
pub fn fuzzy_score(query: &str, target: &str) -> Option<f64> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let t: Vec<char> = target.to_lowercase().chars().collect();
    if q.is_empty() {
        return Some(0.0);
    }
    let mut score = 0.0;
    let mut ti = 0;
    let mut run = 0;
    for &c in &q {
        let found = (ti..t.len()).find(|&j| t[j] == c)?;
        run = if found == ti { run + 1 } else { 1 };
        score += 1.0 + run as f64 * 2.0;
        if found == 0 {
            score += 5.0;
        }
        if found > 0 && (t[found - 1].is_whitespace() || matches!(t[found - 1], '#' | '.' | '_' | '-')) {
            score += 3.0;
        }
        ti = found + 1;
    }
    Some(score - t.len() as f64 * 0.01)
}

/// What a palette query is restricted to, from its first character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Everything.
    All,
    /// `/…`: commands only.
    Commands,
    /// `#…`: channels only.
    Channels,
    /// `@…`: people and direct messages only.
    People,
}

/// Split a palette query into its scope and the text to match. `#` stays in the text
/// (channel labels start with it); `/` and `@` are dropped.
pub fn scope_of(query: &str) -> (Scope, &str) {
    let q = query.trim_start();
    if let Some(r) = q.strip_prefix('/') {
        (Scope::Commands, r)
    } else if let Some(r) = q.strip_prefix('@') {
        (Scope::People, r)
    } else if q.starts_with('#') {
        (Scope::Channels, q)
    } else {
        (Scope::All, q)
    }
}

/// Fuzzy cases both clients must score identically (the app's vitest reads them as JSON).
pub const FUZZY_CASES: &[(&str, &str)] = &[
    ("", "#general"),
    ("gen", "#general"),
    ("#gen", "#general"),
    ("gnrl", "#general"),
    ("xyz", "#general"),
    ("bla", "blackberry"),
    ("ber", "blackberry"),
    ("net inv", "network invite"),
    ("ni", "network invite"),
    ("join", "join"),
    ("jn", "join"),
    ("Q", "query"),
    ("wtch", "#watch"),
    ("songs", "#songs"),
    ("jpo", "jpod"),
    ("se", "server list"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_prefix_and_runs_higher() {
        let s = |q, t| fuzzy_score(q, t);
        assert!(s("xyz", "#general").is_none());
        assert!(s("gen", "#general").unwrap() > s("gnrl", "#general").unwrap());
        assert!(s("bla", "blackberry").unwrap() > s("ber", "blackberry").unwrap());
        assert!(s("join", "join").unwrap() > s("join", "#rejoinder").unwrap());
        assert_eq!(s("", "x"), Some(0.0));
        assert!(s("ni", "network invite").is_some());
    }

    #[test]
    fn scopes() {
        assert_eq!(scope_of("/net"), (Scope::Commands, "net"));
        assert_eq!(scope_of("@bla"), (Scope::People, "bla"));
        assert_eq!(scope_of("#gen"), (Scope::Channels, "#gen"));
        assert_eq!(scope_of("gen"), (Scope::All, "gen"));
    }

    #[test]
    fn catalog_commands_parse() {
        // Every no-argument entry runs as-is through the shared parser.
        for c in CATALOG.iter().filter(|c| c.args == Args::None) {
            let line = format!("/{}", c.name);
            assert!(crate::parse(&line).is_ok(), "{line}");
        }
        // Every entry names a real command.
        for c in CATALOG {
            let first = c.name.split(' ').next().unwrap();
            assert!(crate::HELP.iter().any(|(n, _)| *n == first), "{}", c.name);
        }
    }
}
