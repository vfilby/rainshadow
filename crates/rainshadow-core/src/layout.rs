//! My sidebar layout (SPEC §8.10): the order of my networks, and my own sections and
//! channel order inside each network. A child module of `engine`.
//!
//! Private to me: nothing here goes to the network, only to my other devices, through
//! each network's devices group. It lives in `local.json`. A channel I never placed
//! falls back to the shared layout: my section with its shared group's name if I have
//! one, else a section for that group after mine, else the unnamed section at the top;
//! A to Z among the unplaced. With no layout at all, that is the shared layout as before.
//!
//! Sections exist while they hold a channel: moving the last one out drops the section.
//! The unnamed section always comes first.

use rainshadow_proto::app::{LayoutSection, MAX_LAYOUT_SECTIONS, MAX_SECTION_NAME};

use super::*;
use crate::engine::local::{LayoutRec, SectionRec};
use crate::store::hex;

/// Most channels one [`AppBody::ChannelLayout`] lists (channels I left still count: my
/// other device may be in them).
const MAX_LAYOUT_CHANNELS: usize = 1024;
/// Most networks one [`AppBody::NetworkOrder`] lists.
const MAX_ORDER_NETWORKS: usize = 256;

/// A network's channels as I see them: sections in order, each with its channels.
pub(crate) type Sections = Vec<(String, Vec<ChannelId>)>;

/// 16 bytes from 32 hex characters (network and channel IDs are both 16 bytes).
fn id16(h: &str) -> Option<[u8; 16]> {
    ChannelId::from_hex(h).map(|c| c.0)
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn find(sections: &Sections, ch: ChannelId) -> Option<(usize, usize)> {
    sections.iter().enumerate().find_map(|(si, (_, cs))| cs.iter().position(|c| *c == ch).map(|ci| (si, ci)))
}

/// The unnamed section first, no empty sections.
fn tidy(sections: &mut Sections) {
    sections.retain(|(_, cs)| !cs.is_empty());
    if let Some(i) = sections.iter().position(|(n, _)| n.is_empty())
        && i > 0
    {
        let top = sections.remove(i);
        sections.insert(0, top);
    }
}

/// A section name from the UI or another device: no control characters, trimmed, at
/// most [`MAX_SECTION_NAME`] bytes.
fn section_name(s: &str) -> Result<String> {
    let s = names::strip_unsafe(s).trim().to_string();
    if s.len() > MAX_SECTION_NAME {
        return Err(ClientError::Invalid(format!("a section name is at most {MAX_SECTION_NAME} bytes")));
    }
    Ok(s)
}

impl Engine {
    fn layout_key(net: NetworkId) -> String {
        hex(&net.0)
    }

    /// `net`'s channels in my layout (see the module doc).
    pub(crate) fn channel_sections(&self, net: NetworkId) -> Sections {
        let Ok(n) = self.net(net) else { return Vec::new() };
        let mut chans: Vec<(ChannelId, String, String)> = channel_displays(n)
            .into_iter()
            .zip(&n.channels)
            .map(|(display, c)| {
                let gid = &c.group.group_id.0;
                let group =
                    if !c.closed && self.dir_entry(net, gid).is_some() { self.dir_meta(net, gid).group } else { String::new() };
                (cid(c), display, group)
            })
            .collect();
        let mut out: Sections = Vec::new();
        let mut placed = HashSet::new();
        if let Some(rec) = self.local.layouts.get(&Self::layout_key(net)) {
            for s in &rec.sections {
                let cs: Vec<ChannelId> = s
                    .channels
                    .iter()
                    .filter_map(|h| ChannelId::from_hex(h))
                    .filter(|c| chans.iter().any(|(x, _, _)| x == c) && placed.insert(*c))
                    .collect();
                match out.iter_mut().find(|(name, _)| same_name(name, &s.name)) {
                    Some((_, v)) => v.extend(cs),
                    None => out.push((s.name.clone(), cs)),
                }
            }
        }
        chans.retain(|(c, _, _)| !placed.contains(c));
        chans.sort_by_cached_key(|(_, d, g)| (g.to_lowercase(), d.to_lowercase(), d.clone()));
        for (c, _, group) in chans {
            match out.iter_mut().find(|(name, _)| same_name(name, &group)) {
                Some((_, v)) => v.push(c),
                None => out.push((group, vec![c])),
            }
        }
        tidy(&mut out);
        out
    }

    /// Where a channel sits: (its section, `None` for the unnamed one; its position in
    /// the network's list).
    pub(crate) fn channel_place(&self, net: NetworkId, ch: ChannelId) -> (Option<String>, u32) {
        let mut i = 0u32;
        for (name, cs) in self.channel_sections(net) {
            if let Some(p) = cs.iter().position(|c| *c == ch) {
                return (Some(name).filter(|n| !n.is_empty()), i + p as u32);
            }
            i += cs.len() as u32;
        }
        (None, i)
    }

    /// My networks in my order (see [`AppBody::NetworkOrder`]).
    pub(crate) fn network_order(&self) -> Vec<NetworkId> {
        let all: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        let mut out: Vec<NetworkId> =
            self.local.net_order.iter().filter_map(|h| all.iter().find(|n| hex(&n.0) == *h).copied()).collect();
        out.dedup();
        for n in all {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    pub(crate) fn network_sort(&self, net: NetworkId) -> u32 {
        self.network_order().iter().position(|n| *n == net).unwrap_or(0) as u32
    }

    /// Follow a change with `BufferUpdated` for every channel of `net` whose section or
    /// place moved since the UI was last told (pushed directly: not through `emit`).
    pub(crate) fn refresh_places(&mut self, net: NetworkId) {
        let mut now = Vec::new();
        let mut i = 0u32;
        for (name, cs) in self.channel_sections(net) {
            let section = Some(name).filter(|n| !n.is_empty());
            for c in cs {
                now.push((c, section.clone(), i));
                i += 1;
            }
        }
        let old = self.places_seen.insert(net, now.clone()).unwrap_or_default();
        for (c, section, sort) in now {
            if old.iter().any(|(x, s, o)| *x == c && *s == section && *o == sort) {
                continue;
            }
            if let Some(info) = self.buffer_info(&BufferId::Channel { network: net, id: c }) {
                self.events.push(Event::BufferUpdated(info));
            }
        }
    }

    // ===================================================================================
    // changing it here
    // ===================================================================================

    fn has_devices_group(&self, net: NetworkId) -> bool {
        self.net(net).is_ok_and(|n| n.devices.is_some())
    }

    fn store_layout(&mut self, net: NetworkId, rec: LayoutRec) {
        self.local.layouts.insert(Self::layout_key(net), rec);
        self.local_dirty = true;
        if self.has_devices_group(net) && !self.layout_out.contains(&net) {
            self.layout_out.push(net);
        }
        self.refresh_places(net);
    }

    fn store_sections(&mut self, net: NetworkId, mut sections: Sections) {
        tidy(&mut sections);
        let sections = sections
            .into_iter()
            .map(|(name, cs)| SectionRec { name, channels: cs.iter().map(|c| c.to_hex()).collect() })
            .collect();
        self.store_layout(net, LayoutRec { sections, at_ms: now_ms() });
    }

    fn channel_of(b: &BufferId) -> Result<(NetworkId, ChannelId)> {
        match b {
            BufferId::Channel { network, id } => Ok((*network, *id)),
            _ => Err(ClientError::Invalid("only channels go in sections".into())),
        }
    }

    /// Put a channel in `section` (`""`: the unnamed one at the top; a new name makes a
    /// section at the end), before `before` if that is in the same section, else last.
    pub fn move_channel(&mut self, b: &BufferId, section: &str, before: Option<&BufferId>) -> Result<()> {
        let (net, ch) = Self::channel_of(b)?;
        let section = section_name(section)?;
        let mut s = self.channel_sections(net);
        if find(&s, ch).is_none() {
            return Err(ClientError::Invalid("I'm not in that channel".into()));
        }
        for (_, cs) in s.iter_mut() {
            cs.retain(|c| *c != ch);
        }
        let si = match s.iter().position(|(n, _)| same_name(n, &section)) {
            Some(i) => i,
            None => {
                if s.iter().filter(|(_, cs)| !cs.is_empty()).count() >= MAX_LAYOUT_SECTIONS {
                    return Err(ClientError::Invalid(format!("at most {MAX_LAYOUT_SECTIONS} sections")));
                }
                s.push((section, Vec::new()));
                s.len() - 1
            }
        };
        let cs = &mut s[si].1;
        let at = before
            .and_then(|b| Self::channel_of(b).ok())
            .and_then(|(_, x)| cs.iter().position(|c| *c == x))
            .unwrap_or(cs.len());
        cs.insert(at, ch);
        self.store_sections(net, s);
        Ok(())
    }

    /// Move a channel one place up or down; past either end of its section, into the
    /// next section over.
    pub fn step_channel(&mut self, b: &BufferId, up: bool) -> Result<()> {
        let (net, ch) = Self::channel_of(b)?;
        let mut s = self.channel_sections(net);
        let Some((si, ci)) = find(&s, ch) else {
            return Err(ClientError::Invalid("I'm not in that channel".into()));
        };
        let len = s[si].1.len();
        if up && ci > 0 {
            s[si].1.swap(ci, ci - 1);
        } else if up && si > 0 {
            s[si].1.remove(ci);
            s[si - 1].1.push(ch);
        } else if !up && ci + 1 < len {
            s[si].1.swap(ci, ci + 1);
        } else if !up && si + 1 < s.len() {
            s[si].1.remove(ci);
            s[si + 1].1.insert(0, ch);
        } else {
            return Ok(());
        }
        self.store_sections(net, s);
        Ok(())
    }

    fn section_at(s: &Sections, name: &str) -> Result<usize> {
        s.iter()
            .position(|(n, _)| !n.is_empty() && same_name(n, name))
            .ok_or_else(|| ClientError::Invalid(format!("no section called {name}")))
    }

    /// Move a section before `before` (`None`: to the end). The unnamed one stays first.
    pub fn move_section(&mut self, net: NetworkId, name: &str, before: Option<&str>) -> Result<()> {
        let mut s = self.channel_sections(net);
        let sec = s.remove(Self::section_at(&s, name)?);
        let at = before.and_then(|b| s.iter().position(|(n, _)| same_name(n, b))).unwrap_or(s.len());
        s.insert(at, sec);
        self.store_sections(net, s);
        Ok(())
    }

    /// Move a section one place up or down (never above the unnamed one).
    pub fn step_section(&mut self, net: NetworkId, name: &str, up: bool) -> Result<()> {
        let mut s = self.channel_sections(net);
        let i = Self::section_at(&s, name)?;
        match if up { i.checked_sub(1) } else { Some(i + 1) } {
            Some(j) if j < s.len() && !s[j].0.is_empty() => s.swap(i, j),
            _ => return Ok(()),
        }
        self.store_sections(net, s);
        Ok(())
    }

    /// Rename a section. To the name of another one (or `""`): its channels join that one.
    pub fn rename_section(&mut self, net: NetworkId, from: &str, to: &str) -> Result<()> {
        let to = section_name(to)?;
        let mut s = self.channel_sections(net);
        let i = Self::section_at(&s, from)?;
        match s.iter().position(|(n, _)| same_name(n, &to)) {
            Some(j) if j != i => {
                let (_, cs) = s.remove(i);
                let j = if j > i { j - 1 } else { j };
                s[j].1.extend(cs);
            }
            _ => s[i].0 = to,
        }
        self.store_sections(net, s);
        Ok(())
    }

    /// Forget my layout for `net`: back to the channels' shared groups, on every device.
    pub fn reset_layout(&mut self, net: NetworkId) -> Result<()> {
        self.net(net)?;
        self.store_layout(net, LayoutRec { sections: Vec::new(), at_ms: now_ms() });
        Ok(())
    }

    fn store_network_order(&mut self, order: Vec<NetworkId>) {
        self.local.net_order = order.iter().map(|n| hex(&n.0)).collect();
        self.local.net_order_at = now_ms();
        self.local_dirty = true;
        self.order_out = true;
        self.emit_network_order();
    }

    fn emit_network_order(&mut self) {
        for net in self.network_order() {
            if let Ok(info) = self.network_info(net) {
                self.emit(Event::NetworkUpdated(info));
            }
        }
    }

    /// Move a network before `before` (`None`: to the end).
    pub fn move_network(&mut self, net: NetworkId, before: Option<NetworkId>) -> Result<()> {
        self.net(net)?;
        let mut order = self.network_order();
        order.retain(|n| *n != net);
        let at = before.and_then(|b| order.iter().position(|n| *n == b)).unwrap_or(order.len());
        order.insert(at, net);
        self.store_network_order(order);
        Ok(())
    }

    /// Move a network one place up or down.
    pub fn step_network(&mut self, net: NetworkId, up: bool) -> Result<()> {
        let mut order = self.network_order();
        let Some(i) = order.iter().position(|n| *n == net) else {
            return Err(ClientError::Invalid("no such network".into()));
        };
        match if up { i.checked_sub(1) } else { Some(i + 1) } {
            Some(j) if j < order.len() => order.swap(i, j),
            _ => return Ok(()),
        }
        self.store_network_order(order);
        Ok(())
    }

    // ===================================================================================
    // between my devices
    // ===================================================================================

    fn layout_body(&self, net: NetworkId) -> Option<AppBody> {
        let rec = self.local.layouts.get(&Self::layout_key(net))?;
        let mut left = MAX_LAYOUT_CHANNELS;
        let sections = rec
            .sections
            .iter()
            .take(MAX_LAYOUT_SECTIONS)
            .map(|s| {
                let channels: Vec<Vec<u8>> =
                    s.channels.iter().filter_map(|h| id16(h)).take(left).map(|c| c.to_vec()).collect();
                left -= channels.len();
                LayoutSection { name: s.name.clone(), channels }
            })
            .collect();
        Some(AppBody::ChannelLayout { sections, at_ms: rec.at_ms })
    }

    fn order_body(&self) -> Option<AppBody> {
        if self.local.net_order_at == 0 {
            return None;
        }
        let nets = self.local.net_order.iter().filter_map(|h| id16(h)).take(MAX_ORDER_NETWORKS).collect();
        Some(AppBody::NetworkOrder { nets, at_ms: self.local.net_order_at })
    }

    /// End of a poll pass: send what changed here.
    pub(super) async fn layout_upkeep(&mut self) {
        for net in std::mem::take(&mut self.layout_out) {
            if let Some(body) = self.layout_body(net)
                && let Err(e) = self.send_devices(net, body).await
            {
                self.report(Some(BufferId::Network(net)), &e);
            }
        }
        if std::mem::take(&mut self.order_out)
            && let Some(body) = self.order_body()
        {
            let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
            for net in nets {
                if self.has_devices_group(net)
                    && let Err(e) = self.send_devices(net, body.clone()).await
                {
                    self.report(Some(BufferId::Network(net)), &e);
                }
            }
        }
    }

    /// A device joined my devices group on `net`: it can't read what was said before, so
    /// say my layout again (with its original time, so it doesn't beat a newer one).
    pub(super) async fn resend_layout(&mut self, net: NetworkId) {
        for body in [self.layout_body(net), self.order_body()].into_iter().flatten() {
            if let Err(e) = self.send_devices(net, body).await {
                self.report(Some(BufferId::Network(net)), &e);
            }
        }
    }

    pub(super) fn apply_channel_layout(&mut self, net: NetworkId, sections: Vec<LayoutSection>, at_ms: u64) {
        let key = Self::layout_key(net);
        if self.local.layouts.get(&key).is_some_and(|r| r.at_ms >= at_ms) {
            return;
        }
        let mut left = MAX_LAYOUT_CHANNELS;
        let sections = sections
            .into_iter()
            .take(MAX_LAYOUT_SECTIONS)
            .filter_map(|s| {
                let name = section_name(&s.name).ok()?;
                let channels: Vec<String> =
                    s.channels.iter().filter_map(|c| ChannelId::from_slice(c)).take(left).map(|c| c.to_hex()).collect();
                left -= channels.len();
                Some(SectionRec { name, channels })
            })
            .collect();
        self.local.layouts.insert(key, LayoutRec { sections, at_ms });
        self.local_dirty = true;
        // Don't send it back: this came from there.
        self.layout_out.retain(|n| *n != net);
        self.refresh_places(net);
    }

    pub(super) fn apply_network_order(&mut self, nets: Vec<[u8; 16]>, at_ms: u64) {
        if self.local.net_order_at >= at_ms {
            return;
        }
        self.local.net_order = nets.iter().take(MAX_ORDER_NETWORKS).map(|n| hex(n)).collect();
        self.local.net_order_at = at_ms;
        self.local_dirty = true;
        self.order_out = false;
        self.emit_network_order();
    }
}
