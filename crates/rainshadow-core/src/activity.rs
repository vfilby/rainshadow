//! A bot's activity line (SPEC §8.13): "thinking…" or "searching email…" beside the
//! composer while a bot works on an answer. A child module of `engine`.
//!
//! It says what the bot itself is doing, nothing about anyone reading or typing: people
//! never send it, and receivers ignore it from members who haven't said they are bots. It
//! lives in memory only. Nothing is stored, echoed, searched, synced to my other devices or
//! woken for, and an update that can't go out now is dropped, not queued.
//!
//! A line lapses [`ACTIVITY_TTL_MS`] after the last update (the bot repeats it while it
//! works) and for good [`ACTIVITY_CAP_MS`] after it was first set, so a stuck bot can't
//! keep it up; it clears at once when the bot says something there, clears it, or leaves.

use super::*;
use crate::api::BotActivity;

/// An update older or newer than this by its sender's clock is ignored (catch-up after
/// being offline, or a clock far off).
pub(crate) const ACTIVITY_SKEW_MS: u64 = 30_000;
/// A line lapses this long after its last update.
pub(crate) const ACTIVITY_TTL_MS: u64 = 30_000;
/// ... and this long after it was first set, refreshed or not, until the bot clears it or
/// says something.
pub(crate) const ACTIVITY_CAP_MS: u64 = 120_000;

/// One bot's line in one buffer.
#[derive(Clone, Debug)]
pub(crate) struct ActivityState {
    pub text: String,
    pub thread: Option<MsgId>,
    /// When it was first set (since the last clear).
    pub first_ms: u64,
    pub expires_ms: u64,
    /// False once it hit [`ACTIVITY_CAP_MS`]: refreshes keep the entry (so the cap holds)
    /// but show nothing.
    pub shown: bool,
}

impl Engine {
    /// `Client::set_activity`.
    pub async fn set_activity(&mut self, b: &BufferId, text: Option<&str>, thread: Option<MsgId>) -> Result<bool> {
        if self.cfg.bot.is_none() {
            return Err(ClientError::NotPermitted("only a bot can set an activity line".into()));
        }
        let g = GroupRef::from_buffer(b)?;
        if !matches!(g, GroupRef::Channel(..) | GroupRef::Query(..)) {
            return Err(ClientError::Invalid("an activity line goes in a channel or a query".into()));
        }
        if let Some(t) = text
            && t.len() > names::MAX_ACTIVITY_LEN
        {
            return Err(ClientError::Invalid(format!(
                "activity text too long (max {} bytes)",
                names::MAX_ACTIVITY_LEN
            )));
        }
        self.grec(&g)?;
        let url = self.net(g.net())?.server_url.clone();
        if self.is_offline(&url) {
            return Ok(false);
        }
        let msg = AppMessage::new(AppBody::Activity { text: text.map(names::strip_unsafe), thread });
        match self.append_msg(&g, &msg, false).await {
            Ok(_) => Ok(true),
            Err(e) if outbox::is_unavailable_err(&e) => {
                self.mark_offline(&url);
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// An `Activity` from `sender` in `g`, sent at `ts_ms` by its clock.
    pub(crate) fn apply_activity(
        &mut self,
        g: &GroupRef,
        sender: MemberId,
        ts_ms: u64,
        text: Option<String>,
        thread: Option<MsgId>,
    ) {
        if !matches!(g, GroupRef::Channel(..) | GroupRef::Query(..)) {
            return;
        }
        let net = g.net();
        let Ok(n) = self.net(net) else { return };
        if sender == n.my_member {
            return;
        }
        let known = n.bots.iter().any(|(m, _)| *m == sender);
        let now = now_ms();
        if now.abs_diff(ts_ms) > ACTIVITY_SKEW_MS {
            return;
        }
        if text.as_ref().is_some_and(|t| t.len() > names::MAX_ACTIVITY_LEN) {
            return;
        }
        // Only bots send these: a fresh one from a member I don't know as a bot means I
        // missed its announcement (offline past the TTL, an older client then), and the
        // line itself is the claim (SPEC §8.13). No extra traffic, unlike re-announcing.
        if !known {
            self.learn_bot(net, sender, None);
        }
        let b = g.buffer();
        let Some(text) = text else {
            self.clear_activity(&b, sender);
            return;
        };
        if text.len() > names::MAX_ACTIVITY_LEN {
            return;
        }
        let text = names::strip_unsafe(&text);
        let key = (b.clone(), sender);
        let expires_ms = now + ACTIVITY_TTL_MS;
        let changed = match self.activity.get_mut(&key) {
            Some(a) => {
                a.expires_ms = expires_ms;
                let changed = a.shown && (a.text != text || a.thread != thread);
                a.text = text.clone();
                a.thread = thread;
                changed
            }
            None => {
                self.activity.insert(
                    key,
                    ActivityState { text: text.clone(), thread, first_ms: now, expires_ms, shown: true },
                );
                true
            }
        };
        if changed {
            let nick = self.display_nick(net, &sender);
            self.emit(Event::Activity(BotActivity {
                buffer: b,
                member: sender,
                nick,
                text: Some(text),
                thread,
                expires_ms,
            }));
        }
    }

    /// Drop `member`'s line in `b`, saying so if it was showing.
    pub(crate) fn clear_activity(&mut self, b: &BufferId, member: MemberId) {
        if let Some(a) = self.activity.remove(&(b.clone(), member))
            && a.shown
        {
            self.emit_activity_cleared(b.clone(), member);
        }
    }

    /// `member` left `g` (or, for the network group, the network): their lines there go.
    pub(crate) fn clear_activity_of_leavers(&mut self, g: &GroupRef, left: &[MemberId]) {
        let net = g.net();
        let gone: Vec<(BufferId, MemberId)> = self
            .activity
            .keys()
            .filter(|(b, m)| {
                left.contains(m)
                    && match g {
                        GroupRef::Network(_) => b.network() == Some(net),
                        _ => *b == g.buffer(),
                    }
            })
            .cloned()
            .collect();
        for (b, m) in gone {
            self.clear_activity(&b, m);
        }
    }

    /// Once per poll pass: lapse lines that weren't refreshed, and hide ones past the cap.
    pub(crate) fn sweep_activity(&mut self) {
        if self.activity.is_empty() {
            return;
        }
        let now = now_ms();
        let mut cleared = Vec::new();
        self.activity.retain(|(b, m), a| {
            let expired = a.expires_ms <= now;
            if a.shown && (expired || now >= a.first_ms + ACTIVITY_CAP_MS) {
                a.shown = false;
                cleared.push((b.clone(), *m));
            }
            !expired
        });
        for (b, m) in cleared {
            self.emit_activity_cleared(b, m);
        }
    }

    fn emit_activity_cleared(&mut self, buffer: BufferId, member: MemberId) {
        let nick = match buffer.network() {
            Some(net) => self.display_nick(net, &member),
            None => short_hex(&member),
        };
        self.emit(Event::Activity(BotActivity { buffer, member, nick, text: None, thread: None, expires_ms: 0 }));
    }

    /// `Client::activity`.
    pub fn activities(&self, b: &BufferId) -> Vec<BotActivity> {
        let now = now_ms();
        let mut out: Vec<(u64, BotActivity)> = self
            .activity
            .iter()
            .filter(|((buf, _), a)| buf == b && a.shown && a.expires_ms > now && now < a.first_ms + ACTIVITY_CAP_MS)
            .map(|((buf, m), a)| {
                let nick = match buf.network() {
                    Some(net) => self.display_nick(net, m),
                    None => short_hex(m),
                };
                (
                    a.first_ms,
                    BotActivity {
                        buffer: buf.clone(),
                        member: *m,
                        nick,
                        text: Some(a.text.clone()),
                        thread: a.thread,
                        expires_ms: a.expires_ms,
                    },
                )
            })
            .collect();
        out.sort_by_key(|(t, _)| *t);
        out.into_iter().map(|(_, a)| a).collect()
    }
}
