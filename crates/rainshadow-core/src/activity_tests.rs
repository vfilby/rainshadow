//! A bot's activity line (SPEC §8.13): only bots send it, only fresh ones from bots show,
//! nothing is stored, and it clears when the bot speaks, clears it, leaves, or stops
//! refreshing it. A child of `adversarial_tests` for its harness.

use super::*;

async fn bot(n: &Net, dir: &Path) -> crate::Client {
    let mut cfg = cfg_with(n.t.clone(), dir);
    cfg.bot = Some("answers questions".into());
    crate::Client::open(cfg).await.unwrap()
}

/// Poll everyone a few rounds and collect `watcher`'s activity events.
async fn poll_activity(watcher: &crate::Client, others: &[&crate::Client]) -> Vec<crate::BotActivity> {
    let mut out = Vec::new();
    for _ in 0..3 {
        for c in others {
            c.poll_once().await.unwrap();
        }
        for e in watcher.poll_once().await.unwrap() {
            if let Event::Activity(a) = e {
                out.push(a);
            }
        }
    }
    out
}

/// alice's network plus orcabot, in #general with alice and bob.
async fn with_bot() -> (Net, crate::Client, BufferId, BufferId) {
    let n = setup().await;
    let orca = bot(&n, n.dirs[3].path()).await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    orca.join_network(&link, "orcabot").await.unwrap();
    poll_all(&[&n.alice, &orca, &n.bob, &n.carol]).await;
    let general = n.alice.create_channel(n.net, "#general", false).await.unwrap();
    n.bob.join_channel(n.net, "#general").await.unwrap();
    n.carol.join_channel(n.net, "#general").await.unwrap();
    orca.join_channel(n.net, "#general").await.unwrap();
    poll_all(&[&n.alice, &orca, &n.bob, &n.carol]).await;
    let at_orca = chan(&orca, n.net, "#general").await;
    (n, orca, general, at_orca)
}

/// Send `body` in `b` as `c`, with its own clock reading `ts_ms`, the way set_activity does.
async fn raw(c: &crate::Client, b: &BufferId, ts_ms: u64, body: AppBody) {
    let g = GroupRef::from_buffer(b).unwrap();
    let msg = AppMessage { nonce: [7; 16], ts_ms, body };
    c.inner.engine.lock().await.append_msg(&g, &msg, false).await.unwrap();
}

#[tokio::test]
async fn a_bots_activity_shows_and_clears_when_it_answers() {
    let (n, orca, general, at_orca) = with_bot().await;
    let root = n.bob.send(&general, "orcabot: what's on my calendar?", None).await.unwrap();
    poll_all(&[&orca]).await;

    assert!(orca.set_activity(&at_orca, Some("checking the calendar\u{202e}"), Some(root)).await.unwrap());
    let seen = poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    let a = &seen[0];
    assert_eq!((a.buffer.clone(), a.nick.as_str()), (general.clone(), "orcabot"));
    assert_eq!(a.text.as_deref(), Some("checking the calendar"), "unsafe characters stripped");
    assert_eq!(a.thread, Some(root));
    assert!(a.expires_ms > now_ms());
    assert_eq!(n.bob.activity(&general).await.len(), 1);

    // Saying the same again only extends it; a new text is a new event.
    orca.set_activity(&at_orca, Some("checking the calendar"), Some(root)).await.unwrap();
    assert!(poll_activity(&n.bob, &[&orca]).await.is_empty());
    orca.set_activity(&at_orca, Some(""), None).await.unwrap();
    let seen = poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(seen.iter().map(|a| a.text.as_deref()).collect::<Vec<_>>(), vec![Some("")]);

    // Nothing of it is a line anywhere, the bot's own buffer included.
    for (c, b) in [(&n.bob, &general), (&orca, &at_orca)] {
        let lines = c.history(b, 100).await.unwrap();
        assert!(!lines.iter().any(|l| l.text.contains("calendar") && l.nick == "orcabot"), "{lines:?}");
    }
    assert!(orca.outbox().await.is_empty());

    // Its answer clears it.
    orca.send(&at_orca, "Two meetings.", Some(root)).await.unwrap();
    let seen = poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].text, None);
    assert!(n.bob.activity(&general).await.is_empty());

    // An explicit clear works too, and a clear of nothing says nothing.
    orca.set_activity(&at_orca, Some("thinking"), None).await.unwrap();
    assert_eq!(poll_activity(&n.bob, &[&orca]).await.len(), 1);
    orca.set_activity(&at_orca, None, None).await.unwrap();
    let seen = poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(seen.iter().map(|a| a.text.clone()).collect::<Vec<_>>(), vec![None]);
    orca.set_activity(&at_orca, None, None).await.unwrap();
    assert!(poll_activity(&n.bob, &[&orca]).await.is_empty());
}

#[tokio::test]
async fn people_cannot_send_it_and_stale_or_spoofed_ones_are_ignored() {
    let (n, orca, general, at_orca) = with_bot().await;
    let at_carol = chan(&n.carol, n.net, "#general").await;

    // A person's client refuses to send one.
    let e = n.carol.set_activity(&at_carol, Some("thinking"), None).await.unwrap_err();
    assert!(matches!(e, ClientError::NotPermitted(_)), "{e}");
    // A bot can't put one in the network buffer, or a long one anywhere.
    assert!(orca.set_activity(&BufferId::Network(n.net), Some(""), None).await.is_err());
    assert!(orca.set_activity(&at_orca, Some(&"x".repeat(65)), None).await.is_err());

    let act = |t: &str| AppBody::Activity { text: Some(t.into()), thread: None };
    // The bot, from a clock a minute off (or catching up on an old one).
    raw(&orca, &at_orca, now_ms() - 60_000, act("old")).await;
    raw(&orca, &at_orca, now_ms() + 60_000, act("future")).await;
    // Too long for the limit.
    raw(&orca, &at_orca, now_ms(), act(&"y".repeat(65))).await;
    // In the network group, where it means nothing.
    raw(&orca, &BufferId::Network(n.net), now_ms(), act("net")).await;
    assert!(poll_activity(&n.bob, &[&orca, &n.carol]).await.is_empty());
    assert!(n.bob.activity(&general).await.is_empty());
    assert!(n.bob.activity(&BufferId::Network(n.net)).await.is_empty());
    let _ = at_carol;
}

async fn bots_of(c: &crate::Client, n: &Net) -> Vec<MemberId> {
    c.inner.engine.lock().await.net(n.net).unwrap().bots.iter().map(|(m, _)| *m).collect()
}

async fn network_notices(c: &crate::Client, n: &Net, needle: &str) -> usize {
    let lines = c.history(&BufferId::Network(n.net), 500).await.unwrap();
    lines.iter().filter(|l| l.text.contains(needle)).count()
}

/// A member who missed a bot's announcement (offline past the TTL, or on a client that
/// didn't know it yet) learns from its first activity line: no re-announcing needed.
#[tokio::test]
async fn a_missed_announcement_is_learned_from_an_activity_line() {
    let (n, orca, general, at_orca) = with_bot().await;
    let orca_id = n.alice.inner.engine.lock().await.t_member(n.net, "orcabot");
    // bob never heard it.
    n.bob.inner.engine.lock().await.net_mut(n.net).unwrap().bots.retain(|(m, _)| *m != orca_id);
    let before = network_notices(&n.bob, &n, "orcabot is a bot").await;

    orca.set_activity(&at_orca, Some("thinking"), None).await.unwrap();
    let seen = poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(bots_of(&n.bob, &n).await.contains(&orca_id));
    assert_eq!(n.bob.activity(&general).await.len(), 1);
    assert_eq!(network_notices(&n.bob, &n, "orcabot is a bot").await, before + 1, "told once");

    // Later lines don't say it again, and its real announcement keeps the mark.
    orca.set_activity(&at_orca, Some("still"), None).await.unwrap();
    poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(network_notices(&n.bob, &n, "orcabot is a bot").await, before + 1);
}

/// A modified client that sends a line anyway claims to be a bot by doing so: it shows,
/// and everyone is told, as for any bot (the mark is a self-claim, SPEC §12).
#[tokio::test]
async fn a_person_sending_one_is_marked_a_bot_for_all_to_see() {
    let (n, _orca, general, _at_orca) = with_bot().await;
    let at_carol = chan(&n.carol, n.net, "#general").await;
    let carol_id = n.alice.inner.engine.lock().await.t_member(n.net, "carolnick");
    let act = |t: &str| AppBody::Activity { text: Some(t.into()), thread: None };
    // A stale or oversized one marks no one.
    raw(&n.carol, &at_carol, now_ms() - 60_000, act("old")).await;
    raw(&n.carol, &at_carol, now_ms(), act(&"y".repeat(65))).await;
    assert!(poll_activity(&n.bob, &[&n.carol]).await.is_empty());
    assert!(!bots_of(&n.bob, &n).await.contains(&carol_id));
    // A fresh one does, and shows.
    raw(&n.carol, &at_carol, now_ms(), act("typing")).await;
    let seen = poll_activity(&n.bob, &[&n.carol]).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(bots_of(&n.bob, &n).await.contains(&carol_id));
    assert_eq!(network_notices(&n.bob, &n, "carolnick is a bot").await, 1);
    assert_eq!(n.bob.activity(&general).await.len(), 1);
}

#[tokio::test]
async fn it_lapses_two_minutes_after_the_last_update() {
    let (n, orca, general, at_orca) = with_bot().await;
    orca.set_activity(&at_orca, Some("thinking"), None).await.unwrap();
    let seen = poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(seen.len(), 1);
    let left = seen[0].expires_ms - now_ms();
    assert!(left > activity::ACTIVITY_TTL_MS - 10_000 && left <= activity::ACTIVITY_TTL_MS, "{left}");
    assert_eq!(activity::ACTIVITY_TTL_MS, 120_000);

    // Not refreshed: lapses at the next pass after the TTL.
    let key = (general.clone(), n.alice.inner.engine.lock().await.t_member(n.net, "orcabot"));
    n.bob.inner.engine.lock().await.activity.get_mut(&key).unwrap().expires_ms = now_ms() - 1;
    let seen = poll_activity(&n.bob, &[]).await;
    assert_eq!(seen.iter().map(|a| a.text.clone()).collect::<Vec<_>>(), vec![None]);
    assert!(n.bob.inner.engine.lock().await.activity.is_empty(), "the entry goes with it");
    assert!(n.bob.activity(&general).await.is_empty());
}

#[tokio::test]
async fn refreshed_it_stays_past_two_minutes_and_a_new_text_extends_it() {
    let (n, orca, general, at_orca) = with_bot().await;
    orca.set_activity(&at_orca, Some("thinking"), None).await.unwrap();
    assert_eq!(poll_activity(&n.bob, &[&orca]).await.len(), 1);
    let key = (general.clone(), n.alice.inner.engine.lock().await.t_member(n.net, "orcabot"));
    let expires = || async { n.bob.inner.engine.lock().await.activity[&key].expires_ms };

    // First shown three minutes ago, about to lapse: a refresh keeps it, no cap.
    {
        let mut e = n.bob.inner.engine.lock().await;
        let a = e.activity.get_mut(&key).unwrap();
        a.first_ms = now_ms() - 3 * 60_000;
        a.expires_ms = now_ms() + 1_000;
    }
    orca.set_activity(&at_orca, Some("thinking"), None).await.unwrap();
    assert!(poll_activity(&n.bob, &[&orca]).await.is_empty(), "same text: no event, no clear");
    assert!(expires().await > now_ms() + activity::ACTIVITY_TTL_MS - 10_000);
    assert_eq!(n.bob.activity(&general).await.len(), 1);

    // A new text extends it the same way, and is shown.
    n.bob.inner.engine.lock().await.activity.get_mut(&key).unwrap().expires_ms = now_ms() + 1_000;
    orca.set_activity(&at_orca, Some("searching email"), None).await.unwrap();
    let seen = poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(seen.iter().map(|a| a.text.as_deref()).collect::<Vec<_>>(), vec![Some("searching email")]);
    assert!(expires().await > now_ms() + activity::ACTIVITY_TTL_MS - 10_000);
    let shown = n.bob.activity(&general).await;
    assert_eq!(shown.iter().map(|a| a.text.as_deref()).collect::<Vec<_>>(), vec![Some("searching email")]);
}

#[tokio::test]
async fn it_clears_when_the_bot_leaves_and_works_in_queries() {
    let (n, orca, general, at_orca) = with_bot().await;
    orca.set_activity(&at_orca, Some("thinking"), None).await.unwrap();
    assert_eq!(poll_activity(&n.bob, &[&orca]).await.len(), 1);
    n.alice.kick(&general, "orcabot", None).await.unwrap();
    let seen = poll_activity(&n.bob, &[&orca, &n.alice]).await;
    assert_eq!(seen.iter().map(|a| a.text.clone()).collect::<Vec<_>>(), vec![None], "{seen:?}");

    let q = orca.open_query(n.net, "bobnick").await.unwrap();
    poll_all(&[&orca, &n.bob]).await;
    orca.set_activity(&q, Some(""), None).await.unwrap();
    let seen = poll_activity(&n.bob, &[&orca]).await;
    assert_eq!(seen.len(), 1);
    assert!(matches!(&seen[0].buffer, BufferId::Query { .. }));
}

#[tokio::test]
async fn offline_it_is_dropped_not_queued() {
    let (n, orca, _general, at_orca) = with_bot().await;
    let url = orca.inner.engine.lock().await.net(n.net).unwrap().server_url.clone();
    orca.inner.engine.lock().await.mark_offline(&url);
    assert!(!orca.set_activity(&at_orca, Some("thinking"), None).await.unwrap());
    assert!(orca.outbox().await.is_empty());
    assert!(poll_activity(&n.bob, &[]).await.is_empty());
}
