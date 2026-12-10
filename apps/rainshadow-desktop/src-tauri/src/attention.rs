//! What deserves the user's attention (GUI.md §5): notification decisions, the dock badge,
//! and notification click-through.
//!
//! Mention detection and mention counts live in core (`ChatLine::mentions_me`,
//! `BufferInfo::mentions`) so the TUI's highlights and the GUI's notifications agree; this
//! module only decides what the *desktop* does with them. Everything is pure or plain state
//! behind a `std::sync::Mutex` (never held across an await).

use std::time::{Duration, Instant};

use rainshadow_core::{BufferId, ChatLine, LineKind};

use crate::dto::{BufferDto, BufferRef};
use crate::settings::{NotificationDetail, SettingsDto};

/// How long after a notification a window activation counts as "clicked the notification"
/// and jumps to its buffer. The notification plugin gives no click callback on macOS
/// (clicking just activates the app), so this is the closest honest approximation.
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

/// Decide whether `line` gets a native notification: it mentions me or is in a query
/// (core's `mentions_me`), notifications are on, and the user isn't already looking at it.
/// `place` is the buffer's title (a channel's display name, `#name~tag` if closed).
pub fn notification_for(
    line: &ChatLine,
    place: Option<&str>,
    view: &ViewState,
    s: &SettingsDto,
) -> Option<Notice> {
    if !s.notifications || !line.mentions_me || line.mine || line.kind == LineKind::Notice {
        return None;
    }
    if view.is_watching(&line.buffer) {
        return None;
    }
    if s.notification_detail == NotificationDetail::Hidden {
        return Some(Notice { title: "rainshadow".into(), body: Some("new message".into()) });
    }
    let title = match &line.buffer {
        BufferId::Query { .. } => format!("{} (query)", line.nick),
        BufferId::Channel { .. } => format!("{} in {}", line.nick, place.unwrap_or("a channel")),
        _ => line.nick.clone(),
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

/// Dock badge: mentions everywhere (every unread query line counts as a mention in core).
/// Not all unreads: IRC channels are noisy. `None` clears the badge.
pub fn badge_count(buffers: &[BufferDto]) -> Option<i64> {
    let n: usize = buffers
        .iter()
        .map(|b| match b.id {
            BufferRef::Query { .. } => b.unread.max(b.mentions),
            _ => b.mentions,
        })
        .sum();
    (n > 0).then_some(n as i64)
}

/// Mutable attention state, one per app.
#[derive(Debug, Default)]
pub struct Attention {
    pub view: ViewState,
    pending_open: Option<(BufferId, Instant)>,
}

impl Attention {
    pub fn remember_notified(&mut self, b: BufferId, now: Instant) {
        self.pending_open = Some((b, now));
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
    use rainshadow_core::NetworkId;
    use rainshadow_proto::ids::MemberId;

    const NET: NetworkId = NetworkId([1; 16]);

    fn chan() -> BufferId {
        BufferId::Channel { network: NET, id: rainshadow_core::ChannelId([3; 16]) }
    }
    fn query() -> BufferId {
        BufferId::Query { network: NET, peer: MemberId([2; 16]) }
    }
    pub(crate) fn line(buffer: BufferId, text: &str, mentions_me: bool) -> ChatLine {
        ChatLine {
            id: None,
            buffer,
            from: Some(MemberId([2; 16])),
            nick: "muninn".into(),
            ts_ms: 0,
            kind: LineKind::Privmsg,
            text: text.into(),
            reply_to: None,
            reply_count: 0,
            edited: false,
            reactions: vec![],
            mine: false,
            mentions_me,
            seq: 0,
            state: Default::default(),
            file: None,
        }
    }

    /// The two inputs are set independently: the frontend's set_view_state (buffer shown,
    /// or None while a dialog covers the pane) and native window focus. Suppress only when
    /// both say the user is looking at that buffer.
    #[test]
    fn view_state_and_focus_combine() {
        let s = SettingsDto::default();
        let l = line(chan(), "alice: ping", true);
        let mut v = ViewState { focused: Some(chan()), window_focused: true };
        assert_eq!(notification_for(&l, Some("#general"), &v, &s), None, "looking at it");
        v.focused = None; // a dialog opened over the pane
        assert!(notification_for(&l, Some("#general"), &v, &s).is_some(), "dialog covers the buffer");
        v.focused = Some(chan());
        v.window_focused = false; // switched to another app
        assert!(notification_for(&l, Some("#general"), &v, &s).is_some(), "window in the background");
        v.window_focused = true;
        assert_eq!(notification_for(&l, Some("#general"), &v, &s), None, "back to it");
    }

    #[test]
    fn notification_decision() {
        let s = SettingsDto { notification_detail: NotificationDetail::NameAndText, ..SettingsDto::default() };
        let away = ViewState { focused: Some(chan()), window_focused: false };
        let watching = ViewState { focused: Some(chan()), window_focused: true };
        let elsewhere = ViewState { focused: Some(query()), window_focused: true };
        let l = line(chan(), "alice: ping", true);

        assert_eq!(notification_for(&line(chan(), "hi all", false), Some("#general"), &away, &s), None);
        assert_eq!(notification_for(&l, Some("#general"), &watching, &s), None);
        let n = notification_for(&l, Some("#general"), &away, &s).unwrap();
        assert_eq!(n.title, "muninn in #general");
        assert_eq!(n.body.as_deref(), Some("alice: ping"));
        assert!(notification_for(&l, Some("#general"), &elsewhere, &s).is_some());

        let q = notification_for(&line(query(), "psst", true), None, &away, &s).unwrap();
        assert_eq!(q.title, "muninn (query)");

        let mut act = line(query(), "waves", true);
        act.kind = LineKind::Action;
        assert_eq!(notification_for(&act, Some("#general"), &away, &s).unwrap().body.as_deref(), Some("* muninn waves"));

        let mut mine = l.clone();
        mine.mine = true;
        assert_eq!(notification_for(&mine, Some("#general"), &away, &s), None);
        let mut notice = l.clone();
        notice.kind = LineKind::Notice;
        assert_eq!(notification_for(&notice, Some("#general"), &away, &s), None);

        let quiet = SettingsDto { notification_detail: NotificationDetail::NameOnly, ..s.clone() };
        let named = notification_for(&l, Some("#general"), &away, &quiet).unwrap();
        assert_eq!((named.title.as_str(), named.body), ("muninn in #general", None));
        let hidden = SettingsDto { notification_detail: NotificationDetail::Hidden, ..s.clone() };
        assert_eq!(
            notification_for(&l, Some("#general"), &away, &hidden),
            Some(Notice { title: "rainshadow".into(), body: Some("new message".into()) })
        );
        assert_eq!(SettingsDto::default().notification_detail, NotificationDetail::NameOnly);
        let off = SettingsDto { notifications: false, ..s.clone() };
        assert_eq!(notification_for(&l, Some("#general"), &away, &off), None);

        let long = line(chan(), &format!("alice {}", "x".repeat(500)), true);
        assert!(notification_for(&long, Some("#general"), &away, &s).unwrap().body.unwrap().chars().count() <= BODY_MAX + 1);

        // markdown is shown as plain text
        let md = line(chan(), "alice: **look** at `this`", true);
        assert_eq!(notification_for(&md, Some("#general"), &away, &s).unwrap().body.as_deref(), Some("alice: look at this"));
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
    fn badge_counts_mentions_and_query_unreads() {
        let mk = |id: BufferRef, unread, mentions| BufferDto {
            id,
            title: String::new(),
            topic: None,
            unread,
            closed: false,
            invite_only: false,
            group: None,
            mentions,
            last_activity_ms: 0,
        };
        let n = "01".repeat(16);
        let bufs = vec![
            mk(BufferRef::Channel { network: n.clone(), id: "03".repeat(16) }, 40, 2),
            mk(BufferRef::Query { network: n.clone(), peer: "x".into() }, 3, 0),
            mk(BufferRef::Status, 9, 0),
        ];
        assert_eq!(badge_count(&bufs), Some(5));
        assert_eq!(badge_count(&[mk(BufferRef::Status, 4, 0)]), None);
    }
}
