//! `/help` text (grouped, with examples) and first-run guidance for the status buffer.

pub struct Entry {
    pub name: &'static str,
    pub usage: &'static str,
    pub what: &'static str,
    pub example: &'static str,
}

const fn e(name: &'static str, usage: &'static str, what: &'static str, example: &'static str) -> Entry {
    Entry { name, usage, what, example }
}

pub const GROUPS: &[(&str, &[Entry])] = &[
    (
        "getting started",
        &[
            e("network", "/network create [<link>] <name> [nick]", "start a new encrypted network with a creation link from a server's owner (you become its op; no link: read the clipboard)", "/network create rainshadow://chat.example/create?v=3&tls=1&t=… kpod alice"),
            e("invite", "/network invite [note]", "make a single-use invite link (copied to the clipboard), with the steps and your fingerprint; the note (who it's for) stays on this machine", "/network invite for granny"),
            e("join-network", "/network join [<link>] <nick>", "join from an invite link (no link: read the clipboard)", "/network join bob"),
        ],
    ),
    (
        "channels and queries",
        &[
            e("join", "/join #chan [secret]", "join an open channel, or create one; secret = never listed, members invite others, shown as #chan~tag (+s works too)", "/join #general"),
            e("list", "/list", "the network's channel directory", "/list"),
            e("invite-chan", "/invite <nick> [#chan]", "add a network member to a channel you're in; a secret one by its tag (any 6+ characters of it)", "/invite bob #offshore~n7edv4"),
            e("query", "/query <nick> · /msg <nick|#chan> <text>", "private conversation (2-member group)", "/query bob"),
            e("part", "/part [reason] · /close", "leave the channel or close the query", "/part heading out to sea"),
            e("topic", "/topic [text]", "show or set the channel topic", "/topic whistle"),
            e("rename", "/rename #newname", "rename a listed channel (its creator or an op)", "/rename #lobby"),
            e("mode", "/mode [invite|open]", "show or set who can join: open = anyone on the network, invite = members /invite (creator or op)", "/mode invite"),
            e("group", "/group [name] · /ungroup", "file the channel under a sidebar group everyone sees (creator or op)", "/group projects"),
            e("names", "/names · /whois <nick>", "member panel (also F3, or click [N users ▸]); fingerprints", "/whois bob"),
        ],
    ),
    (
        "messages and threads",
        &[
            e("me", "/me <text>", "action line", "/me breaches"),
            e("reply", "/reply <msgid> <text>", "reply in a thread (msgids are the dim hex at the right; click one)", "/reply 3fa9 agreed"),
            e("thread", "/thread <msgid>", "open a thread in its panel (or click [reply] or [N replies ▸]; Tab switches the input; Esc closes)", "/thread 3fa9"),
            e("edit", "/edit <msgid> <text>", "edit your own message", "/edit 77b0 fixed typo"),
            e("react", "/react <msgid> <emoji>", "toggle a reaction", "/react 3fa9 🌊"),
            e("attach", "/attach <path> [caption]", "share a file, up to 64 MB (drag a file into the terminal to type its path); end-to-end encrypted", "/attach ~/Desktop/map.png the route"),
            e("save", "/save [msgid] [path]", "save a shared file (default ~/Downloads; never overwrites); no msgid: the selected file, else the newest here. Easier: select its line (Alt-↑) and press s, or click its name. The server keeps files 14 days; ones you open stay with you", "/save · /save 3fa9 ~/Desktop"),
            e("open", "/open [msgid]", "save a shared file, then open it with your default app (documents, pictures, audio, video only); select its line and press o", "/open"),
            e("search", "/search <text> · /search -here <text>", "search local history (all buffers, or this one)", "/search groupinfo"),
            e("retry", "/retry [msgid]", "send failed messages again (same message, same place); try offline servers now", "/retry"),
            e("discard", "/discard [all | <msgid>]", "drop failed messages for good (all: queued ones too; or one msgid)", "/discard all"),
            e("why", "/why <msgid>", "where a message went: sealed for whom, held where and how long (also i on a selected line)", "/why 3fa9"),
        ],
    ),
    (
        "what needs you",
        &[
            e("catchup", "/catchup", "everything new, and what's for you, by network (also Alt-0)", "/catchup"),
            e("done", "/done [network]", "mark everything read there (followed threads too), on this machine only", "/done jpod"),
            e("next", "/next · /back", "the next thing that needs you (Alt-A); the buffer you came from (Alt-<)", "/next"),
            e("follow", "/follow [msgid] · /unfollow [msgid]", "follow a thread: its new replies are for you (threads you start or reply in are followed)", "/follow 3fa9"),
            e("notify", "/notify [all|you|quiet]", "how loud this buffer is: every line, only what's for you, or nothing", "/notify quiet"),
            e("highlight", "/highlight [list] · /highlight add|del <word>", "words that count as mentions on this network", "/highlight add orca"),
        ],
    ),
    (
        "who can read",
        &[
            e("privacy", "/privacy [server|network|here]", "who sees what in this buffer; what the server sees; what others on the network learn; what this machine keeps", "/privacy server"),
            e("verify", "/verify <nick> · /unverify <nick>", "mark that you compared their fingerprint with them (✓ in the member list; on this machine only, and it resets loudly if their key changes)", "/verify blackberry"),
        ],
    ),
    (
        "moderation and membership",
        &[
            e("op", "/op <nick> · /deop <nick>", "grant or drop network op (@)", "/op bob"),
            e("kick", "/kick <nick> [#chan] [reason]", "remove someone from a channel (ops, or the channel's creator)", "/kick mallory #general spam"),
            e("network-kick", "/network kick <nick> [reason]", "remove someone from the whole network, and so from every channel and query (ops)", "/network kick mallory spam"),
            e("nick", "/nick <nick>", "change your nick on this network", "/nick tahlequah"),
            e("pending", "/network pending · /network cancel <id>", "joins waiting for an inviter; stop waiting", "/network cancel 9a1f…"),
            e("invites", "/network invites · /network revoke <id>", "invite links you made; stop an unused one", "/network revoke 51c2…"),
            e("leave", "/network leave [name]", "leave the network and delete its local history (asks to confirm)", "/network leave kpod"),
            e("networks", "/network list · /server list", "networks you're on; the servers they use", "/network list"),
        ],
    ),
    (
        "client",
        &[
            e("set", "/set [<key> <value>]", "show or change TUI settings (saved in tui.conf): runs, theme, threads, …", "/set runs on"),
            e("dev", "/dev [on|off]", "dev mode: group IDs and epochs in the title bar; /dev prints the network's IDs, mailboxes and members", "/dev on"),
            e("buffer", "/buffer <n>","switch buffer, numbered from 0 (also Ctrl-K, Alt-1..9, Ctrl-N/P, or click)", "/buffer 3"),
            e("ids", "/ids", "toggle the msgid column (also F2)", "/ids"),
            e("poll", "/poll", "check the server for new messages now instead of waiting", "/poll"),
            e("help", "/help [command] · /help start", "this help; the first-steps guide", "/help kick"),
            e("quit", "/quit", "exit (Ctrl-C too)", "/quit"),
        ],
    ),
];

pub const KEYS: &[(&str, &str)] = &[
    ("Ctrl-K · Ctrl-G", "palette: jump to a channel, DM or person, or run a command (/ # @ narrow it)"),
    ("Alt-0", "catch-up: everything new, and what's for you"),
    ("Alt-1..9 · Ctrl-N/P · Alt-←/→", "switch buffer (numbered from 0, the status buffer)"),
    ("Alt-A · Alt-<", "the next thing that needs you · back to the buffer you came from"),
    ("PgUp/PgDn · mouse wheel", "scroll; PgUp at the top loads older history"),
    ("Tab", "complete a nick or a /command; with nothing to complete, move the input channel ↔ thread"),
    ("Up/Down", "input history"),
    ("Alt-↑/↓", "select a message; then ↑↓ move, Enter or t opens its thread, r replies there,"),
    ("", "+ react, e edit (yours), y copy its id, u mark unread from it, i info (why), Esc stops"),
    ("", "on a file: s saves it to ~/Downloads, o saves and opens it"),
    ("Alt-W", "show the folded joins and topic changes one by one (again to fold)"),
    ("F2 · F3 · F4", "msgids · member panel · input channel ↔ thread"),
    ("Esc", "close the member panel, then the thread, search or catch-up, then the selection"),
    ("click", "buffer: switch · msgid: reply · nick: insert · file name: save · [N replies ▸]: open thread · [N users ▸]: members"),
    ("Shift-drag (Option in iTerm2)", "select text while the mouse is on; /set mouse off to disable"),
];

/// Usage column width; longer usages put the description on the next line.
const COL: usize = 30;

fn row(out: &mut Vec<String>, left: &str, right: &str) {
    if left.chars().count() <= COL {
        out.push(format!("  {left:<COL$}  {right}"));
    } else {
        out.push(format!("  {left}"));
        out.push(format!("  {:<COL$}  {right}", ""));
    }
}

/// The whole grouped help, as lines. Group titles are unindented, entries indented.
pub fn all() -> Vec<String> {
    let mut out = vec![];
    for (title, entries) in GROUPS {
        out.push(title.to_string());
        for en in entries.iter() {
            row(&mut out, en.usage, en.what);
        }
    }
    out.push("keys".into());
    for (k, d) in KEYS {
        row(&mut out, k, d);
    }
    out.push("/help <command> shows an example · /help start shows the first steps".into());
    out
}

/// Help for one command (by name, alias or group entry).
pub fn one(cmd: &str) -> Option<Vec<String>> {
    let cmd = cmd.trim_start_matches('/');
    let hit = GROUPS.iter().flat_map(|(_, es)| es.iter()).find(|e| {
        e.name == cmd || e.usage.split(" · ").any(|u| u.trim_start_matches('/').split(' ').next() == Some(cmd))
    })?;
    Some(vec![
        hit.usage.to_string(),
        format!("  {}", hit.what),
        format!("  e.g. {}", hit.example),
    ])
}

/// The one-line receipt shown above the input while typing `/name …`: the signature and
/// what it does. `name` may be two words (`network invite`).
pub fn receipt(name: &str) -> Option<String> {
    let first = name.split(' ').next().unwrap_or(name);
    let hit = GROUPS.iter().flat_map(|(_, es)| es.iter()).find(|e| {
        e.usage.split(" · ").any(|u| {
            let u = u.trim_start_matches('/');
            u.starts_with(&format!("{name} ")) || u == name
        })
    });
    let hit = hit.or_else(|| {
        GROUPS.iter().flat_map(|(_, es)| es.iter()).find(|e| {
            e.usage.split(" · ").any(|u| u.trim_start_matches('/').split(' ').next() == Some(first))
        })
    });
    match hit {
        Some(e) => Some(format!("{} · {}", e.usage, e.what)),
        None => {
            let u = crate::command::usage(first);
            (!u.starts_with("unknown")).then(|| u.trim_start_matches("usage: ").to_string())
        }
    }
}

/// What the user should do next, given what's set up. Empty once they're on a network.
pub fn guide(has_server: bool, has_network: bool) -> Vec<String> {
    if has_network {
        return vec![];
    }
    let mut v = vec![
        "first steps".to_string(),
        " → 1. get a link:             a creation link from a server's owner (rainshadow-server ticket),".into(),
        "        or an invite link from someone on a network (for a local demo run scripts/demo.sh)".into(),
        "   2. start or join a network: /network create <creation link> <name> [nick]".into(),
        "        or, with an invite link:   /network join <link> <nick>".into(),
        "        (leave the link out and it's read from the clipboard)".into(),
        "   3. bring others in:        /network invite   (copies a single-use link)".into(),
        "   4. talk:                   /join #general, then just type".into(),
    ];
    if has_server {
        v.push("each new network needs a new creation link; /server list shows the servers you've used".into());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_is_grouped_and_lookups_work() {
        let a = all();
        assert!(a.iter().any(|l| l == "getting started"));
        assert!(a.iter().any(|l| l.contains("/kick <nick> [#chan] [reason]")));
        let k = one("kick").unwrap();
        assert!(k[2].contains("e.g. /kick mallory"));
        assert!(one("/deop").unwrap()[0].contains("/op <nick>"));
        assert!(one("frob").is_none());
        assert!(one("network-kick").unwrap()[0].contains("/network kick <nick> [reason]"));
        assert!(one("dev").unwrap()[0].contains("/dev [on|off]"));
        assert!(!a.iter().any(|l| l.contains("/server add")));
    }

    #[test]
    fn guide_tracks_progress() {
        let g = guide(false, false);
        assert!(g[1].contains("→ 1. get a link"));
        assert!(g.iter().any(|l| l.contains("/network create <creation link> <name>")));
        assert!(!g.iter().any(|l| l.contains("/server add")));
        assert!(guide(true, false).last().unwrap().contains("/server list"));
        assert!(guide(true, true).is_empty());
    }
}
