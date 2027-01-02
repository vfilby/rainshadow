//! The command palette (Ctrl-K): one prompt to jump to a channel, DM, network or person, or
//! to run a command. Same catalog, ranking and `/` `#` `@` scopes as the desktop app's ⌘K
//! (`rainshadow_commands::palette`). Drawn by `ui::draw_palette`; keys in `App::palette_key`.

use rainshadow_commands::palette::{self as shared, Args, Scope};
use rainshadow_core::{BufferId, NetworkId};

use crate::app::BufView;

/// Most items listed at once.
pub const LIMIT: usize = 50;

/// Score taken off commands in an unscoped query (same in the app).
const COMMAND_PENALTY: f64 = 1.0;

/// What a channel is matched on: without its `#` unless the query has one, so `gen` gets
/// the prefix bonus on `#general`.
fn chan_key(name: &str, text: &str) -> String {
    if text.starts_with('#') { name.to_string() } else { name.trim_start_matches('#').to_string() }
}

/// Commands only the TUI has (not in the shared parser).
const TUI_COMMANDS: &[shared::CmdInfo] = &[
    shared::CmdInfo { name: "set", usage: "/set [<key> <value>]", what: "show or change TUI settings", args: Args::Optional },
    shared::CmdInfo { name: "retry", usage: "/retry [msgid]", what: "send failed messages again", args: Args::Optional },
    shared::CmdInfo { name: "discard", usage: "/discard [all | <msgid>]", what: "drop failed messages", args: Args::Required },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Buffer(BufferId),
    /// Open (or create) a DM with this network member.
    Person { network: NetworkId, nick: String },
    /// Join an open channel from the network's directory.
    Join { network: NetworkId, name: String },
    /// Run `line` as typed (`run`), or put it in the input line to finish.
    Command { line: String, run: bool },
}

#[derive(Clone, Debug)]
pub struct Item {
    /// Leading glyph column (`#`, `◘` for a secret channel, `@`, `◆`, `+`, `/`).
    pub glyph: &'static str,
    pub label: String,
    pub hint: String,
    pub unread: usize,
    pub mentions: usize,
    pub target: Target,
}

/// A network member the palette can open a DM with.
#[derive(Clone, Debug)]
pub struct Person {
    pub network: NetworkId,
    pub net_name: String,
    pub nick: String,
}

/// An open channel in a network's directory.
#[derive(Clone, Debug)]
pub struct Listed {
    pub network: NetworkId,
    pub net_name: String,
    pub name: String,
    pub topic: String,
    /// I'm in this very channel (it's among the buffers already).
    pub joined: bool,
}

#[derive(Debug, Default)]
pub struct Palette {
    pub query: String,
    pub sel: usize,
    pub items: Vec<Item>,
    /// Members of every network (loaded once the palette opens).
    pub people: Vec<Person>,
    /// Open channels in every network's directory (same).
    pub listed: Vec<Listed>,
}

impl Palette {
    pub fn new(query: &str) -> Palette {
        Palette { query: query.into(), ..Default::default() }
    }

    pub fn selected(&self) -> Option<&Item> {
        self.items.get(self.sel)
    }

    pub fn move_sel(&mut self, down: bool) {
        if self.items.is_empty() {
            return;
        }
        let n = self.items.len();
        self.sel = if down { (self.sel + 1) % n } else { (self.sel + n - 1) % n };
    }
}

fn buffer_item(b: &BufView, net_name: &str) -> Item {
    let (glyph, hint) = match &b.info.id {
        BufferId::Status => ("◆", "global notices".to_string()),
        BufferId::Network(_) => ("◆", "network".to_string()),
        BufferId::Channel { .. } if b.info.closed => (crate::ui::SECRET_GLYPH, format!("secret · {net_name}")),
        BufferId::Channel { .. } => ("#", net_name.to_string()),
        // No dot: nothing here looks like presence.
        BufferId::Query { .. } => ("@", format!("direct · {net_name}")),
    };
    Item {
        glyph,
        label: b.info.title.clone(),
        hint,
        unread: b.unread,
        mentions: b.mentions,
        target: Target::Buffer(b.info.id.clone()),
    }
}

fn command_item(c: &shared::CmdInfo) -> Item {
    let run = c.args == Args::None;
    Item {
        glyph: "/",
        label: c.usage.to_string(),
        hint: c.what.to_string(),
        unread: 0,
        mentions: 0,
        target: Target::Command { line: if run { format!("/{}", c.name) } else { format!("/{} ", c.name) }, run },
    }
}

/// What to list for `query`. `net_name` names a network by id.
pub fn items(
    bufs: &[BufView],
    people: &[Person],
    listed: &[Listed],
    net_name: impl Fn(NetworkId) -> String,
    query: &str,
) -> Vec<Item> {
    let (scope, text) = shared::scope_of(query);
    let text = text.trim();
    // `#` alone hasn't narrowed anything beyond the scope yet.
    let empty = text.trim_start_matches('#').is_empty();
    let mut cands: Vec<(Item, String)> = Vec::new(); // (item, text it's matched on)
    {
        for b in bufs {
            let keep = matches!(
                (&b.info.id, scope),
                (_, Scope::All) | (BufferId::Channel { .. }, Scope::Channels) | (BufferId::Query { .. }, Scope::People)
            );
            if keep {
                let nn = b.info.id.network().map(&net_name).unwrap_or_default();
                let it = buffer_item(b, &nn);
                let key = chan_key(&it.label, text);
                cands.push((it, key));
            }
        }
    }
    if scope == Scope::Channels || (scope == Scope::All && !empty) {
        for c in listed {
            if !c.joined {
                let hint = if c.topic.is_empty() { format!("join · {}", c.net_name) } else { format!("join · {} · {}", c.net_name, c.topic) };
                cands.push((
                    Item {
                        glyph: "+",
                        label: c.name.clone(),
                        hint,
                        unread: 0,
                        mentions: 0,
                        target: Target::Join { network: c.network, name: c.name.clone() },
                    },
                    chan_key(&c.name, text),
                ));
            }
        }
    }
    if matches!(scope, Scope::All | Scope::People) && !(scope == Scope::All && empty) {
        for p in people {
            let open = bufs.iter().any(|b| {
                matches!(b.info.id, BufferId::Query { network, .. } if network == p.network) && b.info.title == p.nick
            });
            if !open {
                cands.push((
                    Item {
                        glyph: "@",
                        label: p.nick.clone(),
                        hint: format!("start a DM · {}", p.net_name),
                        unread: 0,
                        mentions: 0,
                        target: Target::Person { network: p.network, nick: p.nick.clone() },
                    },
                    p.nick.clone(),
                ));
            }
        }
    }
    if matches!(scope, Scope::All | Scope::Commands) && !(scope == Scope::All && empty) {
        for c in shared::CATALOG.iter().chain(TUI_COMMANDS) {
            cands.push((command_item(c), c.name.to_string()));
        }
    }
    if empty {
        // Nothing typed: what needs attention first (mentions, then unread), then in order.
        let mut v: Vec<Item> = cands.into_iter().map(|(i, _)| i).collect();
        if scope != Scope::Commands {
            v.sort_by_key(|i| (i.mentions == 0, i.unread == 0));
        }
        v.truncate(LIMIT);
        return v;
    }
    let mut scored: Vec<(f64, Item)> = cands
        .into_iter()
        .filter_map(|(it, key)| {
            // A second word may name the network/description: `general jpod`.
            let s = shared::fuzzy_score(text, &key).or_else(|| {
                text.contains(' ').then(|| shared::fuzzy_score(text, &format!("{key} {}", it.hint))).flatten()
            })?;
            // Unscoped, jumping somewhere beats running something on a near tie.
            let s = if scope == Scope::All && it.glyph == "/" { s - COMMAND_PENALTY } else { s };
            Some((s, it))
        })
        .collect();
    // Stable: equal scores keep buffers before people before commands.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(LIMIT).map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainshadow_core::{BufferInfo, ChannelId, MemberId};

    fn view(id: BufferId, title: &str, unread: usize, mentions: usize) -> BufView {
        BufView {
            info: BufferInfo {
                id,
                title: title.into(),
                topic: None,
                unread,
                closed: false,
                invite_only: false,
                group: None,
                section: None,
                sort: 0,
                mentions,
                last_activity_ms: 0,
                for_you: mentions,
                notify: Default::default(),
                read: Default::default(),
            },
            lines: vec![],
            unread,
            mentions,
            highlight: false,
            scroll: 0,
            exhausted: false,
            divider: None,
            left_ms: 0,
            weather_open: false,
            for_you: mentions,
        }
    }

    fn fixture() -> (Vec<BufView>, Vec<Person>) {
        let n = NetworkId([1; 16]);
        let bufs = vec![
            view(BufferId::Status, "status", 0, 0),
            view(BufferId::Network(n), "jpod", 0, 0),
            view(BufferId::Channel { network: n, id: ChannelId([3; 16]) }, "#general", 3, 0),
            view(BufferId::Channel { network: n, id: ChannelId([4; 16]) }, "#songs", 0, 0),
            view(BufferId::Query { network: n, peer: MemberId([2; 16]) }, "blackberry", 1, 1),
        ];
        let people = ["blackberry", "ruffles", "scarlet"]
            .iter()
            .map(|nick| Person { network: n, net_name: "jpod".into(), nick: nick.to_string() })
            .collect();
        (bufs, people)
    }

    fn listed() -> Vec<Listed> {
        ["#general", "#songs", "#rooftop"]
            .iter()
            .map(|c| Listed {
                network: NetworkId([1; 16]),
                net_name: "jpod".into(),
                name: c.to_string(),
                topic: String::new(),
                joined: *c != "#rooftop",
            })
            .collect()
    }

    fn labels(q: &str) -> Vec<String> {
        let (bufs, people) = fixture();
        items(&bufs, &people, &listed(), |_| "jpod".into(), q).into_iter().map(|i| i.label).collect()
    }

    #[test]
    fn empty_query_lists_buffers_by_attention() {
        assert_eq!(labels(""), ["blackberry", "#general", "status", "jpod", "#songs"]);
    }

    #[test]
    fn scopes_and_ranking() {
        assert_eq!(labels("gen")[0], "#general");
        // channels: joined first, then the directory's others to join
        assert_eq!(labels("#"), ["#general", "#songs", "#rooftop"]);
        let (bufs, people) = fixture();
        let it = items(&bufs, &people, &listed(), |_| String::new(), "roof");
        assert_eq!(it[0].target, Target::Join { network: NetworkId([1; 16]), name: "#rooftop".into() });
        // people: open DMs and members without one (blackberry isn't listed twice)
        assert_eq!(labels("@"), ["blackberry", "ruffles", "scarlet"]);
        assert_eq!(labels("@ruf"), ["ruffles"]);
        // commands by name; no-arg ones run, the rest fill the input line
        let (bufs, people) = fixture();
        let it = items(&bufs, &people, &[], |_| String::new(), "/net inv");
        assert_eq!(it[0].label, "/network invite");
        assert_eq!(it[0].target, Target::Command { line: "/network invite".into(), run: true });
        let it = items(&bufs, &people, &[], |_| String::new(), "/join");
        assert_eq!(it[0].target, Target::Command { line: "/join ".into(), run: false });
        assert!(labels("/se").contains(&"/set [<key> <value>]".to_string()), "TUI-only commands too");
        // everything: a person and a command can both match
        let all = labels("le");
        assert!(all.contains(&"scarlet".to_string()), "{all:?}");
        // one letter: places before commands
        assert_eq!(&labels("r")[..2], ["#rooftop", "ruffles"]);
    }
}
