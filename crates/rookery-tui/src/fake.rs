//! In-memory backend with a canned flock, for `rookery --fake` and UI tests.
//! Behaves like the real client at the API level (events for local echo, msgid prefixes,
//! threads, reactions) but does no crypto and no I/O.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rookery_core::{
    BufferId, BufferInfo, ChannelInfo, ChatLine, ClientError, Event, Fingerprint, LineKind,
    Member, MemberId, MsgId, NetworkId, NetworkInfo, Reaction, Result, ServerEntry,
};
use tokio::sync::broadcast;

use crate::backend::Backend;

struct Chan {
    info: ChannelInfo,
    members: Vec<MemberId>,
}

struct Net {
    info: NetworkInfo,
    members: Vec<Member>,
    chans: Vec<Chan>,
}

struct State {
    servers: Vec<ServerEntry>,
    nets: Vec<Net>,
    buffers: Vec<BufferInfo>,
    lines: BTreeMap<BufferId, Vec<ChatLine>>,
    counter: u64,
    now_ms: u64,
    /// Interactive (`--fake`): new lines use wall-clock time. Tests keep a fixed clock.
    live: bool,
}

/// Canned backend. Cheap to clone.
#[derive(Clone)]
pub struct FakeBackend {
    st: Arc<Mutex<State>>,
    tx: broadcast::Sender<Event>,
    /// Simulated flock members answer your messages after a short delay.
    bots: bool,
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn bytes<const N: usize>(seed: u64) -> [u8; N] {
    let mut out = [0u8; N];
    for (i, chunk) in out.chunks_mut(8).enumerate() {
        let v = splitmix(seed.wrapping_mul(1000).wrapping_add(i as u64)).to_le_bytes();
        chunk.copy_from_slice(&v[..chunk.len()]);
    }
    out
}

fn member(seed: u64, nick: &str, op: bool, me: bool) -> Member {
    Member {
        id: MemberId(bytes(seed)),
        nick: nick.into(),
        op,
        fingerprint: Fingerprint(bytes(seed + 77)),
        is_me: me,
    }
}

impl State {
    fn next_id(&mut self) -> MsgId {
        self.counter += 1;
        MsgId(bytes(0x5eed_0000 + self.counter))
    }

    fn tick(&mut self) -> u64 {
        self.now_ms += 1000;
        if self.live {
            let wall = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            self.now_ms = self.now_ms.max(wall);
        }
        self.now_ms
    }

    fn net(&self, id: NetworkId) -> Result<&Net> {
        self.nets.iter().find(|n| n.info.id == id).ok_or(ClientError::NoSuchNetwork)
    }

    fn net_mut(&mut self, id: NetworkId) -> Result<&mut Net> {
        self.nets.iter_mut().find(|n| n.info.id == id).ok_or(ClientError::NoSuchNetwork)
    }

    fn member_by_nick(&self, net: NetworkId, nick: &str) -> Result<Member> {
        self.net(net)?
            .members
            .iter()
            .find(|m| m.nick.eq_ignore_ascii_case(nick))
            .cloned()
            .ok_or_else(|| ClientError::NoSuchNick(nick.into()))
    }

    fn nick_of(&self, net: NetworkId, id: MemberId) -> String {
        self.net(net)
            .ok()
            .and_then(|n| n.members.iter().find(|m| m.id == id))
            .map(|m| m.nick.clone())
            .unwrap_or_else(|| "?".into())
    }

    fn me(&self, net: NetworkId) -> Result<Member> {
        Ok(self.net(net)?.members.iter().find(|m| m.is_me).cloned().expect("me"))
    }

    fn title_of(&self, b: &BufferId) -> String {
        match b {
            BufferId::Status => "status".into(),
            BufferId::Network(n) => self.net(*n).map(|n| n.info.name.clone()).unwrap_or_default(),
            BufferId::Channel { name, .. } => name.clone(),
            BufferId::Query { network, peer } => self.nick_of(*network, *peer),
        }
    }

    fn open_buffer(&mut self, id: BufferId, topic: Option<String>, invite_only: bool) -> BufferInfo {
        if let Some(b) = self.buffers.iter().find(|b| b.id == id) {
            return b.clone();
        }
        let info = BufferInfo { title: self.title_of(&id), id: id.clone(), topic, unread: 0, invite_only };
        self.buffers.push(info.clone());
        self.lines.entry(id).or_default();
        info
    }

    fn push_line(&mut self, l: ChatLine) -> ChatLine {
        self.lines.entry(l.buffer.clone()).or_default().push(l.clone());
        l
    }

    fn notice(&mut self, buffer: &BufferId, marker: &str, text: &str) -> ChatLine {
        let ts = self.tick();
        self.push_line(ChatLine {
            id: None,
            buffer: buffer.clone(),
            from: None,
            nick: marker.into(),
            ts_ms: ts,
            kind: LineKind::Notice,
            text: text.into(),
            reply_to: None,
            reply_count: 0,
            edited: false,
            reactions: vec![],
            mine: false,
        })
    }

    /// Append a message; bumps reply counts up the thread. Returns the line and updated ancestors.
    fn message(
        &mut self,
        buffer: &BufferId,
        from: &Member,
        kind: LineKind,
        text: &str,
        reply_to: Option<MsgId>,
    ) -> (ChatLine, Vec<ChatLine>) {
        let id = self.next_id();
        let ts = self.tick();
        let line = self.push_line(ChatLine {
            id: Some(id),
            buffer: buffer.clone(),
            from: Some(from.id),
            nick: from.nick.clone(),
            ts_ms: ts,
            kind,
            text: text.into(),
            reply_to,
            reply_count: 0,
            edited: false,
            reactions: vec![],
            mine: from.is_me,
        });
        let mut updated = Vec::new();
        let mut cur = reply_to;
        let lines = self.lines.get_mut(buffer).expect("buffer");
        while let Some(p) = cur {
            match lines.iter_mut().find(|l| l.id == Some(p)) {
                Some(pl) => {
                    pl.reply_count += 1;
                    updated.push(pl.clone());
                    cur = pl.reply_to;
                }
                None => break,
            }
        }
        (line, updated)
    }

    fn find_line_mut(&mut self, buffer: &BufferId, id: MsgId) -> Result<&mut ChatLine> {
        self.lines
            .get_mut(buffer)
            .and_then(|v| v.iter_mut().find(|l| l.id == Some(id)))
            .ok_or_else(|| ClientError::NoSuchMsgId(id.to_hex()[..6].into()))
    }
}

impl FakeBackend {
    /// A flock with two networks, channels, a query, a thread, reactions and a highlight.
    /// `start_ms` anchors timestamps (tests pass a constant).
    pub fn new(start_ms: u64, bots: bool) -> Self {
        let (tx, _) = broadcast::channel(1024);
        let mut st = State {
            servers: vec![ServerEntry { url: "http://127.0.0.1:7878".into(), ttl_secs: 14 * 86400 }],
            nets: vec![],
            buffers: vec![],
            lines: BTreeMap::new(),
            counter: 0,
            now_ms: start_ms,
            live: false,
        };
        st.open_buffer(BufferId::Status, None, false);

        let corv = NetworkId(bytes(1));
        let me = member(10, "huginn", true, true);
        let mun = member(11, "muninn", true, false);
        let corvus = member(12, "corvus", false, false);
        let poe = member(13, "poe", false, false);
        let lenore = member(14, "lenore", false, false);
        let all = vec![me.clone(), mun.clone(), corvus.clone(), poe.clone(), lenore.clone()];
        let ids = |ms: &[&Member]| ms.iter().map(|m| m.id).collect::<Vec<_>>();
        st.nets.push(Net {
            info: NetworkInfo {
                id: corv,
                name: "corvidae".into(),
                server_url: "http://127.0.0.1:7878".into(),
                my_member: me.id,
                my_nick: me.nick.clone(),
                my_fingerprint: me.fingerprint,
                i_am_op: true,
                member_count: all.len(),
            },
            members: all.clone(),
            chans: vec![
                Chan {
                    info: ChannelInfo {
                        name: "#general".into(),
                        topic: "Nevermore · be kind to the flock".into(),
                        invite_only: false,
                        joined: true,
                        member_count: Some(5),
                    },
                    members: ids(&[&me, &mun, &corvus, &poe, &lenore]),
                },
                Chan {
                    info: ChannelInfo {
                        name: "#lore".into(),
                        topic: "myths, omens, Odin's ravens".into(),
                        invite_only: false,
                        joined: false,
                        member_count: None,
                    },
                    members: ids(&[&mun, &poe]),
                },
                Chan {
                    info: ChannelInfo {
                        name: "#nest".into(),
                        topic: "ops only".into(),
                        invite_only: true,
                        joined: true,
                        member_count: Some(2),
                    },
                    members: ids(&[&me, &mun]),
                },
            ],
        });
        let nb = BufferId::Network(corv);
        st.open_buffer(nb.clone(), None, false);
        st.notice(&nb, "--", "network corvidae: 5 members, you are an op");

        let general = BufferId::Channel { network: corv, name: "#general".into() };
        st.open_buffer(general.clone(), Some("Nevermore · be kind to the flock".into()), false);
        st.notice(&general, "-->", "huginn joined #general");
        st.notice(&general, "--", "topic: Nevermore · be kind to the flock (set by muninn)");
        let (root, _) = st.message(&general, &mun, LineKind::Privmsg, "has anyone seen a stale join slot after an external commit?", None);
        let rid = root.id;
        st.message(&general, &corvus, LineKind::Privmsg, "only when the committer went offline before republishing", rid);
        let (r2, _) = st.message(&general, &poe, LineKind::Privmsg, "quoth the server: 409", rid);
        st.message(&general, &lenore, LineKind::Action, "caws approvingly", None);
        let (hl, _) = st.message(&general, &mun, LineKind::Privmsg, "huginn: can you look at the GroupInfo republish path?", None);
        st.message(&general, &corvus, LineKind::Privmsg, "mailboxes rotate every epoch, so the server can't link them", None);
        if let Some(id) = r2.id {
            let l = st.find_line_mut(&general, id).expect("line");
            l.reactions.push(Reaction { emoji: "🪶".into(), nicks: vec!["huginn".into(), "lenore".into()] });
        }
        let _ = hl;

        let nest = BufferId::Channel { network: corv, name: "#nest".into() };
        st.open_buffer(nest.clone(), Some("ops only".into()), true);
        st.notice(&nest, "-->", "huginn created #nest (+i)");
        st.message(&nest, &mun, LineKind::Privmsg, "invite-only: not listed in the directory, server sees only a random mailbox", None);

        let q = BufferId::Query { network: corv, peer: mun.id };
        st.open_buffer(q.clone(), None, false);
        st.message(&q, &mun, LineKind::Privmsg, "thought and memory, reporting in", None);
        st.message(&q, &me, LineKind::Privmsg, "flying out at dawn", None);

        // Second network.
        let nw = NetworkId(bytes(2));
        let me2 = member(20, "huginn", false, true);
        let sent = member(21, "sentinel", true, false);
        st.nets.push(Net {
            info: NetworkInfo {
                id: nw,
                name: "night-watch".into(),
                server_url: "http://127.0.0.1:7878".into(),
                my_member: me2.id,
                my_nick: me2.nick.clone(),
                my_fingerprint: me2.fingerprint,
                i_am_op: false,
                member_count: 2,
            },
            members: vec![me2.clone(), sent.clone()],
            chans: vec![Chan {
                info: ChannelInfo {
                    name: "#watch".into(),
                    topic: "all quiet".into(),
                    invite_only: false,
                    joined: true,
                    member_count: Some(2),
                },
                members: vec![me2.id, sent.id],
            }],
        });
        st.open_buffer(BufferId::Network(nw), None, false);
        let w = BufferId::Channel { network: nw, name: "#watch".into() };
        st.open_buffer(w.clone(), Some("all quiet".into()), false);
        st.message(&w, &sent, LineKind::Privmsg, "all quiet on the wall", None);

        st.live = bots;
        FakeBackend { st: Arc::new(Mutex::new(st)), tx, bots }
    }

    fn emit(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().expect("fake state")
    }

    fn post(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>, kind: LineKind) -> Result<MsgId> {
        let net = buffer.network().ok_or_else(|| ClientError::Invalid("can't send to status".into()))?;
        let (line, ups) = {
            let mut st = self.lock();
            let me = st.me(net)?;
            if !st.buffers.iter().any(|b| &b.id == buffer) {
                return Err(ClientError::NoSuchBuffer);
            }
            st.message(buffer, &me, kind, text, reply_to)
        };
        let id = line.id.expect("id");
        self.emit(Event::Line(line));
        for u in ups {
            self.emit(Event::LineUpdated(u));
        }
        if self.bots && kind == LineKind::Privmsg {
            self.spawn_bot_reply(buffer.clone(), net, text.to_string(), id);
        }
        Ok(id)
    }

    fn spawn_bot_reply(&self, buffer: BufferId, net: NetworkId, text: String, parent: MsgId) {
        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(900)).await;
            let reply = {
                let st = this.lock();
                let Ok(n) = st.net(net) else { return };
                let pool: Vec<Member> = match &buffer {
                    BufferId::Query { peer, .. } => n.members.iter().filter(|m| m.id == *peer).cloned().collect(),
                    BufferId::Channel { name, .. } => {
                        let ids = n.chans.iter().find(|c| &c.info.name == name).map(|c| c.members.clone()).unwrap_or_default();
                        n.members.iter().filter(|m| !m.is_me && ids.contains(&m.id)).cloned().collect()
                    }
                    _ => n.members.iter().filter(|m| !m.is_me).cloned().collect(),
                };
                if pool.is_empty() {
                    return;
                }
                let who = pool[(text.len() + st.counter as usize) % pool.len()].clone();
                let lines = ["caw.", "nevermore.", "noted, flying it over to the drop", "quoth the raven: lgtm", "the mailbox rotated; read you on the next epoch"];
                (who, lines[text.len() % lines.len()])
            };
            let (who, msg) = reply;
            let threaded = text.ends_with('?');
            let (line, ups) = {
                let mut st = this.lock();
                st.message(&buffer, &who, LineKind::Privmsg, msg, threaded.then_some(parent))
            };
            this.emit(Event::Line(line));
            for u in ups {
                this.emit(Event::LineUpdated(u));
            }
        });
    }
}

#[async_trait]
impl Backend for FakeBackend {
    fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    fn start(&self) {}

    async fn poll_once(&self) -> Result<Vec<Event>> {
        Ok(vec![])
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn add_server(&self, url: &str, _write_token: &str) -> Result<ServerEntry> {
        let e = ServerEntry { url: url.into(), ttl_secs: 14 * 86400 };
        let mut st = self.lock();
        if !st.servers.iter().any(|s| s.url == url) {
            st.servers.push(e.clone());
        }
        Ok(e)
    }

    async fn servers(&self) -> Vec<ServerEntry> {
        self.lock().servers.clone()
    }

    async fn create_network(&self, server: Option<&str>, name: &str, nick: &str) -> Result<NetworkId> {
        let (info, buf, note) = {
            let mut st = self.lock();
            let url = match server {
                Some(s) => s.to_string(),
                None => st.servers.first().map(|s| s.url.clone()).ok_or(ClientError::NoServer)?,
            };
            st.counter += 1;
            let id = NetworkId(bytes(900 + st.counter));
            let me = member(1000 + st.counter, nick, true, true);
            st.nets.push(Net {
                info: NetworkInfo {
                    id,
                    name: name.into(),
                    server_url: url,
                    my_member: me.id,
                    my_nick: nick.into(),
                    my_fingerprint: me.fingerprint,
                    i_am_op: true,
                    member_count: 1,
                },
                members: vec![me],
                chans: vec![],
            });
            let b = BufferId::Network(id);
            let info = st.open_buffer(b.clone(), None, false);
            let note = st.notice(&b, "--", &format!("created network {name}; you are {nick} (@)"));
            (id, info, note)
        };
        self.emit(Event::BufferOpened(buf));
        self.emit(Event::Line(note));
        Ok(info)
    }

    async fn create_invite(&self, network: NetworkId) -> Result<String> {
        let st = self.lock();
        let n = st.net(network)?;
        if !n.info.i_am_op {
            return Err(ClientError::NotPermitted("only ops can invite to the network".into()));
        }
        let tok = MsgId(bytes(4242 + st.counter)).to_hex();
        Ok(format!(
            "rookery://127.0.0.1:7878/i/{}?k={}#fp={}",
            &tok[..22],
            &tok[22..],
            n.info.my_fingerprint.to_hex()
        ))
    }

    async fn join_network(&self, link: &str, nick: &str) -> Result<()> {
        if !link.starts_with("rookery://") {
            return Err(ClientError::Invalid("not a rookery:// link".into()));
        }
        let (info, buf) = {
            let mut st = self.lock();
            st.counter += 1;
            let id = NetworkId(bytes(5000 + st.counter));
            let me = member(6000 + st.counter, nick, false, true);
            let op = member(7000 + st.counter, "inviter", true, false);
            let info = NetworkInfo {
                id,
                name: format!("joined-{}", st.counter),
                server_url: "http://127.0.0.1:7878".into(),
                my_member: me.id,
                my_nick: nick.into(),
                my_fingerprint: me.fingerprint,
                i_am_op: false,
                member_count: 2,
            };
            st.nets.push(Net { info: info.clone(), members: vec![me, op], chans: vec![] });
            let buf = st.open_buffer(BufferId::Network(id), None, false);
            (info, buf)
        };
        self.emit(Event::BufferOpened(buf));
        self.emit(Event::NetworkJoined(info));
        Ok(())
    }

    async fn networks(&self) -> Vec<NetworkInfo> {
        self.lock().nets.iter().map(|n| n.info.clone()).collect()
    }

    async fn set_nick(&self, network: NetworkId, nick: &str) -> Result<()> {
        let note = {
            let mut st = self.lock();
            if st.net(network)?.members.iter().any(|m| !m.is_me && m.nick.eq_ignore_ascii_case(nick)) {
                return Err(ClientError::Invalid(format!("nick {nick} is taken")));
            }
            let n = st.net_mut(network)?;
            let old = n.info.my_nick.clone();
            n.info.my_nick = nick.into();
            for m in n.members.iter_mut().filter(|m| m.is_me) {
                m.nick = nick.into();
            }
            st.notice(&BufferId::Network(network), "--", &format!("{old} is now known as {nick}"))
        };
        self.emit(Event::Line(note));
        self.emit(Event::MembersChanged(BufferId::Network(network)));
        Ok(())
    }

    async fn set_op(&self, network: NetworkId, nick: &str, grant: bool) -> Result<()> {
        let note = {
            let mut st = self.lock();
            if !st.net(network)?.info.i_am_op {
                return Err(ClientError::NotPermitted("you are not an op".into()));
            }
            let target = st.member_by_nick(network, nick)?;
            let n = st.net_mut(network)?;
            for m in n.members.iter_mut().filter(|m| m.id == target.id) {
                m.op = grant;
            }
            let me = n.info.my_nick.clone();
            let mode = if grant { "+o" } else { "-o" };
            st.notice(&BufferId::Network(network), "--", &format!("mode {mode} {} by {me}", target.nick))
        };
        self.emit(Event::Line(note));
        self.emit(Event::MembersChanged(BufferId::Network(network)));
        Ok(())
    }

    async fn list_channels(&self, network: NetworkId) -> Result<Vec<ChannelInfo>> {
        let st = self.lock();
        Ok(st
            .net(network)?
            .chans
            .iter()
            .filter(|c| !c.info.invite_only || c.info.joined)
            .map(|c| c.info.clone())
            .collect())
    }

    async fn create_channel(&self, network: NetworkId, name: &str, invite_only: bool) -> Result<BufferId> {
        let (b, buf, note) = {
            let mut st = self.lock();
            let me = st.me(network)?;
            let n = st.net_mut(network)?;
            if n.chans.iter().any(|c| c.info.name == name) {
                return Err(ClientError::Invalid(format!("{name} already exists")));
            }
            n.chans.push(Chan {
                info: ChannelInfo {
                    name: name.into(),
                    topic: String::new(),
                    invite_only,
                    joined: true,
                    member_count: Some(1),
                },
                members: vec![me.id],
            });
            let b = BufferId::Channel { network, name: name.into() };
            let buf = st.open_buffer(b.clone(), None, invite_only);
            let mode = if invite_only { " (+i)" } else { "" };
            let note = st.notice(&b, "-->", &format!("{} created {name}{mode}", me.nick));
            (b, buf, note)
        };
        self.emit(Event::BufferOpened(buf));
        self.emit(Event::Line(note));
        if !invite_only {
            self.emit(Event::DirectoryChanged(network));
        }
        Ok(b)
    }

    async fn join_channel(&self, network: NetworkId, name: &str) -> Result<BufferId> {
        let (b, buf, note) = {
            let mut st = self.lock();
            let me = st.me(network)?;
            let n = st.net_mut(network)?;
            let c = n
                .chans
                .iter_mut()
                .find(|c| c.info.name == name && (!c.info.invite_only || c.info.joined))
                .ok_or_else(|| ClientError::NoSuchChannel(name.into()))?;
            c.info.joined = true;
            if !c.members.contains(&me.id) {
                c.members.push(me.id);
            }
            c.info.member_count = Some(c.members.len());
            let (topic, io) = (c.info.topic.clone(), c.info.invite_only);
            let b = BufferId::Channel { network, name: name.into() };
            let buf = st.open_buffer(b.clone(), (!topic.is_empty()).then_some(topic), io);
            let note = st.notice(&b, "-->", &format!("{} joined {name}", me.nick));
            (b, buf, note)
        };
        self.emit(Event::BufferOpened(buf));
        self.emit(Event::Line(note));
        Ok(b)
    }

    async fn invite(&self, channel: &BufferId, nick: &str) -> Result<()> {
        let BufferId::Channel { network, name } = channel else {
            return Err(ClientError::Invalid("/invite needs a channel".into()));
        };
        let note = {
            let mut st = self.lock();
            let target = st.member_by_nick(*network, nick)?;
            let me = st.me(*network)?;
            let n = st.net_mut(*network)?;
            let c = n
                .chans
                .iter_mut()
                .find(|c| &c.info.name == name)
                .ok_or_else(|| ClientError::NoSuchChannel(name.clone()))?;
            if c.members.contains(&target.id) {
                return Err(ClientError::Invalid(format!("{nick} is already in {name}")));
            }
            c.members.push(target.id);
            c.info.member_count = Some(c.members.len());
            st.notice(channel, "-->", &format!("{} joined {name} (invited by {})", target.nick, me.nick))
        };
        self.emit(Event::Line(note));
        self.emit(Event::MembersChanged(channel.clone()));
        Ok(())
    }

    async fn part(&self, buffer: &BufferId, _reason: Option<&str>) -> Result<()> {
        {
            let mut st = self.lock();
            match buffer {
                BufferId::Channel { network, name } => {
                    let me = st.me(*network)?;
                    let n = st.net_mut(*network)?;
                    if let Some(c) = n.chans.iter_mut().find(|c| &c.info.name == name) {
                        c.info.joined = false;
                        c.members.retain(|m| *m != me.id);
                        c.info.member_count = None;
                    }
                }
                BufferId::Query { .. } => {}
                _ => return Err(ClientError::Invalid("can only /part channels and queries".into())),
            }
            st.buffers.retain(|b| &b.id != buffer);
            st.lines.remove(buffer);
        }
        self.emit(Event::BufferClosed(buffer.clone()));
        Ok(())
    }

    async fn set_topic(&self, channel: &BufferId, topic: &str) -> Result<()> {
        let BufferId::Channel { network, name } = channel else {
            return Err(ClientError::Invalid("/topic needs a channel".into()));
        };
        let (note, by) = {
            let mut st = self.lock();
            let me = st.me(*network)?;
            let n = st.net_mut(*network)?;
            let c = n
                .chans
                .iter_mut()
                .find(|c| &c.info.name == name)
                .ok_or_else(|| ClientError::NoSuchChannel(name.clone()))?;
            c.info.topic = topic.into();
            for b in st.buffers.iter_mut().filter(|b| &b.id == channel) {
                b.topic = Some(topic.into());
            }
            (st.notice(channel, "--", &format!("{} changed the topic to: {topic}", me.nick)), me.nick)
        };
        self.emit(Event::Topic { buffer: channel.clone(), topic: topic.into(), by: Some(by) });
        self.emit(Event::Line(note));
        Ok(())
    }

    async fn open_query(&self, network: NetworkId, nick: &str) -> Result<BufferId> {
        let (b, buf) = {
            let mut st = self.lock();
            let peer = st.member_by_nick(network, nick)?;
            if peer.is_me {
                return Err(ClientError::Invalid("that's you".into()));
            }
            let b = BufferId::Query { network, peer: peer.id };
            let buf = st.open_buffer(b.clone(), None, false);
            (b, buf)
        };
        self.emit(Event::BufferOpened(buf));
        Ok(b)
    }

    async fn send(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>) -> Result<MsgId> {
        self.post(buffer, text, reply_to, LineKind::Privmsg)
    }

    async fn send_action(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>) -> Result<MsgId> {
        self.post(buffer, text, reply_to, LineKind::Action)
    }

    async fn edit(&self, buffer: &BufferId, target: MsgId, text: &str) -> Result<()> {
        let l = {
            let mut st = self.lock();
            let l = st.find_line_mut(buffer, target)?;
            if !l.mine {
                return Err(ClientError::NotPermitted("you can only edit your own messages".into()));
            }
            l.text = text.into();
            l.edited = true;
            l.clone()
        };
        self.emit(Event::LineUpdated(l));
        Ok(())
    }

    async fn react(&self, buffer: &BufferId, target: MsgId, emoji: &str, remove: bool) -> Result<()> {
        let l = {
            let mut st = self.lock();
            let net = buffer.network().ok_or(ClientError::NoSuchBuffer)?;
            let me = st.me(net)?.nick;
            let l = st.find_line_mut(buffer, target)?;
            match l.reactions.iter_mut().position(|r| r.emoji == emoji) {
                Some(i) => {
                    let r = &mut l.reactions[i];
                    r.nicks.retain(|n| n != &me);
                    if !remove {
                        r.nicks.push(me);
                    }
                    if r.nicks.is_empty() {
                        l.reactions.remove(i);
                    }
                }
                None if !remove => l.reactions.push(Reaction { emoji: emoji.into(), nicks: vec![me] }),
                None => {}
            }
            l.clone()
        };
        self.emit(Event::LineUpdated(l));
        Ok(())
    }

    async fn mark_read(&self, _buffer: &BufferId) {}

    async fn buffers(&self) -> Vec<BufferInfo> {
        self.lock().buffers.clone()
    }

    async fn names(&self, buffer: &BufferId) -> Result<Vec<Member>> {
        let st = self.lock();
        let net = buffer.network().ok_or(ClientError::NoSuchBuffer)?;
        let n = st.net(net)?;
        Ok(match buffer {
            BufferId::Channel { name, .. } => {
                let c = n.chans.iter().find(|c| &c.info.name == name).ok_or_else(|| ClientError::NoSuchChannel(name.clone()))?;
                n.members.iter().filter(|m| c.members.contains(&m.id)).cloned().collect()
            }
            BufferId::Query { peer, .. } => n.members.iter().filter(|m| m.is_me || m.id == *peer).cloned().collect(),
            _ => n.members.clone(),
        })
    }

    async fn whois(&self, network: NetworkId, nick: &str) -> Result<Member> {
        self.lock().member_by_nick(network, nick)
    }

    async fn history(&self, buffer: &BufferId, limit: usize) -> Result<Vec<ChatLine>> {
        let st = self.lock();
        let v = st.lines.get(buffer).ok_or(ClientError::NoSuchBuffer)?;
        Ok(v[v.len().saturating_sub(limit)..].to_vec())
    }

    async fn thread(&self, buffer: &BufferId, root: MsgId) -> Result<Vec<ChatLine>> {
        let st = self.lock();
        let v = st.lines.get(buffer).ok_or(ClientError::NoSuchBuffer)?;
        let mut ids = vec![root];
        let mut out = Vec::new();
        for l in v {
            let is_root = l.id == Some(root);
            let in_thread = l.reply_to.is_some_and(|p| ids.contains(&p));
            if is_root || in_thread {
                if let Some(id) = l.id {
                    ids.push(id);
                }
                out.push(l.clone());
            }
        }
        if out.is_empty() {
            return Err(ClientError::NoSuchMsgId(root.to_hex()[..6].into()));
        }
        Ok(out)
    }

    async fn resolve_msgid(&self, buffer: &BufferId, hex_prefix: &str) -> Result<MsgId> {
        if hex_prefix.len() < 4 {
            return Err(ClientError::Invalid("msgid prefix needs at least 4 hex chars".into()));
        }
        let st = self.lock();
        let v = st.lines.get(buffer).ok_or(ClientError::NoSuchBuffer)?;
        let hits: Vec<MsgId> = v.iter().filter_map(|l| l.id).filter(|id| id.matches_prefix(hex_prefix)).collect();
        match hits.as_slice() {
            [one] => Ok(*one),
            [] => Err(ClientError::NoSuchMsgId(hex_prefix.into())),
            _ => Err(ClientError::AmbiguousMsgId(hex_prefix.into())),
        }
    }
}
