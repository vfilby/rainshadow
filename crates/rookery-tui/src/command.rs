//! Input-line parsing (SPEC §10). Pure: no I/O, fully unit-tested.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Plain text (or `//text`, which sends a literal leading slash).
    Say(String),
    ServerAdd { url: String, token: String },
    ServerList,
    NetworkCreate { name: String, nick: Option<String> },
    NetworkInvite,
    NetworkJoin { link: String, nick: String },
    NetworkList,
    Nick(String),
    Join { channel: String, invite_only: bool },
    Invite { nick: String, channel: Option<String> },
    Part(Option<String>),
    Topic(Option<String>),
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
    Op(String),
    Deop(String),
    Buffer(usize),
    Close,
    Poll,
    /// Toggle the dimmed msgid column.
    Ids,
    Help(Option<String>),
    Quit,
}

/// Command name and usage, for `/help` and error messages.
pub const HELP: &[(&str, &str)] = &[
    ("server", "/server add <url> <token> | /server list"),
    ("network", "/network create <name> [nick] | invite | join <link> <nick> | list"),
    ("nick", "/nick <nick>"),
    ("join", "/join #chan [+i]"),
    ("invite", "/invite <nick> [#chan]"),
    ("part", "/part [reason]"),
    ("topic", "/topic [text]"),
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
    ("op", "/op <nick>"),
    ("deop", "/deop <nick>"),
    ("buffer", "/buffer <n>   (also Alt-1..9, Ctrl-N/P)"),
    ("close", "/close"),
    ("poll", "/poll"),
    ("ids", "/ids   toggle message-id column"),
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
            ("add", a) => match word(a) {
                (url, t) if !url.is_empty() && !t.trim().is_empty() && !t.contains(' ') => {
                    Command::ServerAdd { url: url.into(), token: t.trim().into() }
                }
                _ => return bad(),
            },
            ("list", "") | ("", "") => Command::ServerList,
            _ => return bad(),
        },
        "network" | "net" => match word(args) {
            ("create", a) => match word(a) {
                ("", _) => return bad(),
                (n, nick) => Command::NetworkCreate {
                    name: n.into(),
                    nick: opt(nick).map(|s| word(&s).0.to_string()),
                },
            },
            ("invite", "") => Command::NetworkInvite,
            ("join", a) => match word(a) {
                (link, nick) if !link.is_empty() && !nick.is_empty() => {
                    Command::NetworkJoin { link: link.into(), nick: word(nick).0.into() }
                }
                _ => return bad(),
            },
            ("list", "") | ("", "") => Command::NetworkList,
            _ => return bad(),
        },
        "nick" => match word(args) {
            (n, "") if !n.is_empty() => Command::Nick(n.into()),
            _ => return bad(),
        },
        "join" | "j" => match word(args) {
            ("", _) => return bad(),
            (c, "") => Command::Join { channel: chan_name(c), invite_only: false },
            (c, "+i") => Command::Join { channel: chan_name(c), invite_only: true },
            _ => return bad(),
        },
        "invite" => match word(args) {
            ("", _) => return bad(),
            (n, c) => Command::Invite { nick: n.into(), channel: opt(c).map(|c| chan_name(&c)) },
        },
        "part" | "leave" => Command::Part(opt(args)),
        "topic" => Command::Topic(opt(args)),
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
        "op" => match word(args) {
            (n, "") if !n.is_empty() => Command::Op(n.into()),
            _ => return bad(),
        },
        "deop" => match word(args) {
            (n, "") if !n.is_empty() => Command::Deop(n.into()),
            _ => return bad(),
        },
        "buffer" | "b" => match args.trim().parse::<usize>() {
            Ok(n) if n >= 1 => Command::Buffer(n),
            _ => return bad(),
        },
        "close" | "wc" => Command::Close,
        "poll" => Command::Poll,
        "ids" => Command::Ids,
        "help" => Command::Help(opt(args).map(|s| s.trim_start_matches('/').to_lowercase())),
        "quit" | "exit" => Command::Quit,
        _ => return Err(usage(&name)),
    };
    Ok(cmd)
}

fn is_hex(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_hexdigit())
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
        assert_eq!(
            parse("/server add http://127.0.0.1:7878 tok123"),
            Ok(Command::ServerAdd { url: "http://127.0.0.1:7878".into(), token: "tok123".into() })
        );
        assert!(parse("/server add http://x").is_err());
        assert_eq!(
            parse("/network create corvidae"),
            Ok(Command::NetworkCreate { name: "corvidae".into(), nick: None })
        );
        assert_eq!(
            parse("/network create corvidae huginn"),
            Ok(Command::NetworkCreate { name: "corvidae".into(), nick: Some("huginn".into()) })
        );
        assert_eq!(parse("/network invite"), Ok(Command::NetworkInvite));
        assert_eq!(
            parse("/network join rookery://h/x?y muninn"),
            Ok(Command::NetworkJoin { link: "rookery://h/x?y".into(), nick: "muninn".into() })
        );
        assert!(parse("/network join rookery://x").is_err());
    }

    #[test]
    fn channels() {
        assert_eq!(
            parse("/join #General"),
            Ok(Command::Join { channel: "#general".into(), invite_only: false })
        );
        assert_eq!(
            parse("/join ops +i"),
            Ok(Command::Join { channel: "#ops".into(), invite_only: true })
        );
        assert!(parse("/join #a +x").is_err());
        assert_eq!(
            parse("/invite bob #ops"),
            Ok(Command::Invite { nick: "bob".into(), channel: Some("#ops".into()) })
        );
        assert_eq!(parse("/invite bob"), Ok(Command::Invite { nick: "bob".into(), channel: None }));
        assert_eq!(parse("/part"), Ok(Command::Part(None)));
        assert_eq!(parse("/part bye all"), Ok(Command::Part(Some("bye all".into()))));
        assert_eq!(parse("/topic"), Ok(Command::Topic(None)));
        assert_eq!(parse("/topic nevermore"), Ok(Command::Topic(Some("nevermore".into()))));
    }

    #[test]
    fn messages() {
        assert_eq!(
            parse("/msg #general hi all"),
            Ok(Command::Msg { target: "#general".into(), text: "hi all".into() })
        );
        assert_eq!(parse("/me caws"), Ok(Command::Me("caws".into())));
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
            parse("/react a1b2 🐦‍⬛"),
            Ok(Command::React { prefix: "a1b2".into(), emoji: "🐦‍⬛".into() })
        );
    }

    #[test]
    fn misc() {
        assert_eq!(parse("/buffer 3"), Ok(Command::Buffer(3)));
        assert!(parse("/buffer 0").is_err());
        assert_eq!(parse("/QUIT"), Ok(Command::Quit));
        assert_eq!(parse("/help /join"), Ok(Command::Help(Some("join".into()))));
        assert_eq!(parse("/op bob"), Ok(Command::Op("bob".into())));
        assert_eq!(parse("/query alice"), Ok(Command::Query("alice".into())));
        assert_eq!(parse("/whois alice"), Ok(Command::Whois("alice".into())));
        let e = parse("/frobnicate").unwrap_err();
        assert!(e.contains("unknown command"), "{e}");
        assert!(parse("/nick").unwrap_err().starts_with("usage: /nick"));
    }
}
