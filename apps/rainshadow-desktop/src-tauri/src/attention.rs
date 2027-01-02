//! What deserves the user's attention (GUI.md §5): notification decisions, the dock badge,
//! and notification click-through.
//!
//! Mention detection and mention counts live in core (`ChatLine::mentions_me`,
//! `BufferInfo::mentions`) so the TUI's highlights and the GUI's notifications agree; this
//! module only decides what the *desktop* does with them. Everything is pure or plain state
//! behind a `std::sync::Mutex` (never held across an await).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use rainshadow_core::{BufferId, ChatLine, LineKind};

use crate::dto::{BufferDto, NotifyLevelDto};
use crate::settings::{NotificationDetail, SettingsDto};

/// How long after a notification a window activation counts as "clicked the notification"
/// and jumps to its buffer. The notification plugin gives no click callback on macOS
/// (clicking just activates the app), so this is the closest honest approximation. On Linux
/// the notification server does report the click but activates nothing itself, so there
/// [`Attention::clicked`] is used instead (native.rs) and this only covers focusing the window
/// by hand soon after.
pub const CLICK_THROUGH_WINDOW: Duration = Duration::from_secs(30);

/// What the user is looking at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewState {
    /// The buffer shown in the main pane (from the frontend via `set_view_state`).
    pub focused: Option<BufferId>,
    /// Tracked from window focus events in Rust.
    pub window_focused: bool,
}

impl ViewState {
    pub fn is_watching(&self, b: &BufferId) -> bool {
        self.window_focused && self.focused.as_ref() == Some(b)
    }
}

/// A notification to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: Option<String>,
}

const BODY_MAX: usize = 200;

/// Decide whether `line` gets a native notification: it is for you (a DM, a mention or
/// highlight word, a reply to me, a reply in a thread I follow: core's `for_you`, so the
/// TUI's hotlist agrees), its buffer isn't quiet, notifications are on, and the user isn't
/// already looking at it.
/// `place` is the buffer as last seen (title: a channel's display name, `#name~tag` if
/// closed; notify level); `network` is the network's name, so the title always says where.
pub fn notification_for(
    line: &ChatLine,
    place: Option<&BufferDto>,
    network: Option<&str>,
    view: &ViewState,
    s: &SettingsDto,
) -> Option<Notice> {
    if !s.notifications || line.mine || line.kind == LineKind::Notice || line.for_you.is_none() {
        return None;
    }
    if place.is_some_and(|b| b.notify == NotifyLevelDto::Quiet) {
        return None;
    }
    if view.is_watching(&line.buffer) {
        return None;
    }
    if s.notification_detail == NotificationDetail::Hidden {
        return Some(Notice { title: "rainshadow".into(), body: Some("new message".into()) });
    }
    let title = match &line.buffer {
        BufferId::Query { .. } => format!("{} (direct)", line.nick),
        BufferId::Channel { .. } => {
            format!("{} in {}", line.nick, place.map(|b| b.title.as_str()).unwrap_or("a channel"))
        }
        _ => line.nick.clone(),
    };
    let title = match network {
        Some(n) => format!("{title} · {n}"),
        None => title,
    };
    let body = (s.notification_detail == NotificationDetail::NameAndText).then(|| {
        // Notifications are plain text: drop the markdown markup.
        let plain = rainshadow_commands::markdown::plain(&line.text);
        let text = match (&line.file, line.kind) {
            (Some(f), _) if plain.is_empty() => format!("📎 {}", f.name),
            (Some(f), _) => format!("📎 {} · {plain}", f.name),
            (None, LineKind::Action) => format!("* {} {plain}", line.nick),
            (None, _) => plain,
        };
        if text.chars().count() > BODY_MAX {
            format!("{}…", text.chars().take(BODY_MAX).collect::<String>())
        } else {
            text
        }
    });
    Some(Notice { title, body })
}

/// Dock badge: unseen for-you items everywhere (core counts 0 for quiet buffers), the
/// same count the sidebar shows. Not all unreads: IRC channels are noisy. `None` clears it.
pub fn badge_count(buffers: &[BufferDto]) -> Option<i64> {
    let n: usize = buffers.iter().map(|b| b.for_you).sum();
    (n > 0).then_some(n as i64)
}

/// How many shown notifications a reported click can still be matched to.
const CLICKABLE: usize = 32;

/// Mutable attention state, one per app.
#[derive(Debug, Default)]
pub struct Attention {
    pub view: ViewState,
    pending_open: Option<(BufferId, Instant)>,
    /// The latest notifications by id, for a click the platform reports (Linux).
    shown: VecDeque<(i32, BufferId)>,
    next_id: i32,
}

impl Attention {
    pub fn remember_notified(&mut self, b: BufferId, now: Instant) {
        self.pending_open = Some((b, now));
    }

    /// An id for a notification about `b`, remembered so [`Self::clicked`] can find `b` again.
    pub fn notification_id(&mut self, b: BufferId) -> i32 {
        self.next_id = self.next_id.wrapping_add(1);
        if self.shown.len() == CLICKABLE {
            self.shown.pop_front();
        }
        self.shown.push_back((self.next_id, b));
        self.next_id
    }

    /// The notification with `id` was clicked: its buffer, if it is still remembered. The
    /// window activation that follows must not open the latest notification's buffer as well.
    pub fn clicked(&mut self, id: i32) -> Option<BufferId> {
        self.pending_open = None;
        self.shown.iter().find(|(n, _)| *n == id).map(|(_, b)| b.clone())
    }

    /// The window was activated: if that happened shortly after a notification, return
    /// the notified buffer to open (once).
    pub fn take_click_through(&mut self, now: Instant) -> Option<BufferId> {
        let (b, at) = self.pending_open.take()?;
        (now.duration_since(at) <= CLICK_THROUGH_WINDOW).then_some(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::BufferRef;
    use rainshadow_core::NetworkId;
    use rainshadow_proto::ids::MemberId;

    const NET: NetworkId = NetworkId([1; 16]);

    fn chan() -> BufferId {
        BufferId::Channel { network: NET, id: rainshadow_core::ChannelId([3; 16]) }
    }
    fn query() -> BufferId {
        BufferId::Query { network: NET, peer: MemberId([2; 16]) }
    }
    /// `for_you`: an unseen line that needs me (Direct in a query, else Mention).
    pub(crate) fn line(buffer: BufferId, text: &str, for_you: bool) -> ChatLine {
        let reason = match buffer {
            BufferId::Query { .. } => rainshadow_core::ForYouReason::Direct,
            _ => rainshadow_core::ForYouReason::Mention,
        };
        ChatLine {
            id: None,
            buffer,
            from: Some(MemberId([2; 16])),
            nick: "blackberry".into(),
            ts_ms: 0,
            kind: LineKind::Privmsg,
            text: text.into(),
            reply_to: None,
            reply_count: 0,
            edited: false,
            reactions: vec![],
            mine: false,
            mentions_me: for_you,
            seq: 0,
            state: Default::default(),
            file: None,
            change: None,
            for_you: for_you.then_some(reason),
        }
    }

    fn mk(id: BufferRef, title: &str, for_you: usize, notify: NotifyLevelDto) -> BufferDto {
        BufferDto {
            id,
            title: title.into(),
            topic: None,
            unread: 40,
            closed: false,
            invite_only: false,
            group: None,
            section: None,
            sort: 0,
            mentions: 0,
            last_activity_ms: 0,
            for_you,
            notify,
            read: Default::default(),
        }
    }

    fn general() -> BufferDto {
        mk((&chan()).into(), "#general", 0, NotifyLevelDto::All)
    }

    /// The two inputs are set independently: the frontend's set_view_state (buffer shown,
    /// or None while a dialog covers the pane) and native window focus. Suppress only when
    /// both say the user is looking at that buffer.
    #[test]
    fn view_state_and_focus_combine() {
        let s = SettingsDto::default();
        let g = general();
        let l = line(chan(), "alice: ping", true);
        let mut v = ViewState { focused: Some(chan()), window_focused: true };
        assert_eq!(notification_for(&l, Some(&g), None, &v, &s), None, "looking at it");
        v.focused = None; // a dialog opened over the pane
        assert!(notification_for(&l, Some(&g), None, &v, &s).is_some(), "dialog covers the buffer");
        v.focused = Some(chan());
        v.window_focused = false; // switched to another app
        assert!(notification_for(&l, Some(&g), None, &v, &s).is_some(), "window in the background");
        v.window_focused = true;
        assert_eq!(notification_for(&l, Some(&g), None, &v, &s), None, "back to it");
    }

    #[test]
    fn notification_decision() {
        let s = SettingsDto { notification_detail: NotificationDetail::NameAndText, ..SettingsDto::default() };
        let away = ViewState { focused: Some(chan()), window_focused: false };
        let watching = ViewState { focused: Some(chan()), window_focused: true };
        let elsewhere = ViewState { focused: Some(query()), window_focused: true };
        let g = general();
        let g = Some(&g);
        let l = line(chan(), "alice: ping", true);

        // Only for-you lines notify, whatever the buffer's level.
        assert_eq!(notification_for(&line(chan(), "hi all", false), g, None, &away, &s), None);
        assert_eq!(notification_for(&l, g, None, &watching, &s), None);
        let n = notification_for(&l, g, Some("jpod"), &away, &s).unwrap();
        assert_eq!(n.title, "blackberry in #general · jpod");
        assert_eq!(n.body.as_deref(), Some("alice: ping"));
        assert!(notification_for(&l, g, None, &elsewhere, &s).is_some());

        let q = notification_for(&line(query(), "psst", true), None, None, &away, &s).unwrap();
        assert_eq!(q.title, "blackberry (direct)");

        let mut act = line(query(), "waves", true);
        act.kind = LineKind::Action;
        assert_eq!(notification_for(&act, g, None, &away, &s).unwrap().body.as_deref(), Some("* blackberry waves"));

        let mut mine = l.clone();
        mine.mine = true;
        assert_eq!(notification_for(&mine, g, None, &away, &s), None);
        let mut notice = l.clone();
        notice.kind = LineKind::Notice;
        assert_eq!(notification_for(&notice, g, None, &away, &s), None);

        let quiet = SettingsDto { notification_detail: NotificationDetail::NameOnly, ..s.clone() };
        let named = notification_for(&l, g, None, &away, &quiet).unwrap();
        assert_eq!((named.title.as_str(), named.body), ("blackberry in #general", None));
        let hidden = SettingsDto { notification_detail: NotificationDetail::Hidden, ..s.clone() };
        assert_eq!(
            notification_for(&l, g, Some("jpod"), &away, &hidden),
            Some(Notice { title: "rainshadow".into(), body: Some("new message".into()) })
        );
        assert_eq!(SettingsDto::default().notification_detail, NotificationDetail::NameOnly);
        let off = SettingsDto { notifications: false, ..s.clone() };
        assert_eq!(notification_for(&l, g, None, &away, &off), None);

        let long = line(chan(), &format!("alice {}", "x".repeat(500)), true);
        assert!(notification_for(&long, g, None, &away, &s).unwrap().body.unwrap().chars().count() <= BODY_MAX + 1);

        // markdown is shown as plain text
        let md = line(chan(), "alice: **look** at `this`", true);
        assert_eq!(notification_for(&md, g, None, &away, &s).unwrap().body.as_deref(), Some("alice: look at this"));
    }

    /// Notify levels (C17): quiet buffers never notify, even for a mention or a DM; "for you"
    /// and "all" both notify for-you lines only.
    #[test]
    fn quiet_buffers_never_notify() {
        let s = SettingsDto::default();
        let away = ViewState::default();
        for (level, notifies) in
            [(NotifyLevelDto::All, true), (NotifyLevelDto::ForYou, true), (NotifyLevelDto::Quiet, false)]
        {
            let b = mk((&chan()).into(), "#general", 1, level);
            assert_eq!(notification_for(&line(chan(), "alice: ping", true), Some(&b), None, &away, &s).is_some(), notifies);
            assert_eq!(notification_for(&line(chan(), "hi all", false), Some(&b), None, &away, &s), None);
            let d = mk((&query()).into(), "blackberry", 1, level);
            assert_eq!(notification_for(&line(query(), "psst", true), Some(&d), None, &away, &s).is_some(), notifies);
        }
    }

    /// For you is core's decision, not just mentions: a reply to me or in a followed thread
    /// notifies without my nick in it; a mention already seen (`for_you` cleared) doesn't.
    #[test]
    fn for_you_reasons_beyond_mentions_notify() {
        use rainshadow_core::{ForYouReason, MsgId};
        let s = SettingsDto::default();
        let away = ViewState::default();
        let g = general();
        for reason in [ForYouReason::ReplyToMe, ForYouReason::FollowedThread { root: MsgId([8; 32]) }] {
            let mut l = line(chan(), "agreed", false);
            l.for_you = Some(reason);
            assert!(notification_for(&l, Some(&g), None, &away, &s).is_some());
        }
        let mut seen = line(chan(), "alice: ping", true);
        seen.for_you = None;
        assert_eq!(notification_for(&seen, Some(&g), None, &away, &s), None);
    }

    #[test]
    fn click_through_only_soon_and_once() {
        let mut a = Attention::default();
        let t0 = Instant::now();
        a.remember_notified(query(), t0);
        assert_eq!(a.take_click_through(t0 + Duration::from_secs(5)), Some(query()));
        assert_eq!(a.take_click_through(t0 + Duration::from_secs(6)), None);
        a.remember_notified(query(), t0);
        assert_eq!(a.take_click_through(t0 + CLICK_THROUGH_WINDOW + Duration::from_secs(1)), None);
    }

    #[test]
    fn a_reported_click_opens_that_notifications_buffer() {
        let mut a = Attention::default();
        let t0 = Instant::now();
        let first = a.notification_id(query());
        let second = a.notification_id(chan());
        a.remember_notified(chan(), t0);
        assert_eq!(a.clicked(first), Some(query()));
        assert_eq!(a.take_click_through(t0), None, "the click replaces the approximation");
        assert_eq!(a.clicked(second), Some(chan()));
        for _ in 0..CLICKABLE {
            a.notification_id(chan());
        }
        assert_eq!(a.clicked(first), None, "forgotten");
    }

    #[test]
    fn badge_counts_for_you_items_only() {
        let bufs = vec![
            mk((&chan()).into(), "#general", 2, NotifyLevelDto::All),
            mk((&query()).into(), "blackberry", 3, NotifyLevelDto::All),
            mk(BufferRef::Status, "status", 0, NotifyLevelDto::ForYou),
        ];
        assert_eq!(badge_count(&bufs), Some(5), "ordinary unread lines (40 each) don't count");
        assert_eq!(badge_count(&[mk(BufferRef::Status, "status", 0, NotifyLevelDto::Quiet)]), None);
    }
}
