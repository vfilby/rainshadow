//! Bots (SPEC §8.13): a member whose client says it is a bot is marked as one for everyone,
//! including members who join after it said so. A child of `adversarial_tests` for its
//! harness.

use super::*;

async fn bot(n: &Net, dir: &Path, about: &str) -> crate::Client {
    let mut cfg = cfg_with(n.t.clone(), dir);
    cfg.bot = Some(about.into());
    crate::Client::open(cfg).await.unwrap()
}

async fn texts(c: &crate::Client, b: &BufferId) -> Vec<String> {
    c.history(b, 200).await.unwrap().into_iter().map(|l| l.text).collect()
}

#[tokio::test]
async fn a_bot_is_marked_for_everyone_and_for_later_joiners() {
    let n = setup().await;
    let orca = bot(&n, n.dirs[3].path(), "CI results\u{202e} for jpod").await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    orca.join_network(&link, "orcabot").await.unwrap();
    poll_all(&[&n.alice, &orca, &n.bob, &n.carol]).await;

    // Marked in whois for a member, with the bidi override stripped from its description.
    let m = n.bob.whois(n.net, "orcabot").await.unwrap();
    assert_eq!(m.bot.as_deref(), Some("CI results for jpod"));
    assert!(n.bob.whois(n.net, "alicenick").await.unwrap().bot.is_none());
    // The network buffer says what that means, once.
    let said = texts(&n.bob, &BufferId::Network(n.net)).await;
    let notice = "orcabot is a bot: whoever runs it can read every channel it is in";
    assert_eq!(said.iter().filter(|t| *t == notice).count(), 1, "{said:?}");
    // The bot knows it's one.
    assert!(orca.whois(n.net, "orcabot").await.unwrap().bot.is_some());

    // Added to a secret channel: the join notice says it's a bot.
    let inner = n.alice.create_channel(n.net, "#inner", true).await.unwrap();
    n.alice.invite(&inner, "orcabot").await.unwrap();
    poll_all(&[&n.alice, &orca, &n.bob]).await;
    let said = texts(&n.alice, &inner).await;
    assert!(said.iter().any(|t| t.starts_with("orcabot (bot) has joined #inner~")), "{said:?}");
    assert!(n.alice.names(&inner).await.unwrap().iter().any(|m| m.nick == "orcabot" && m.bot.is_some()));

    // Someone who joins later never saw the first announcement; the bot says it again.
    let later_dir = tempfile::tempdir().unwrap();
    let later = client(&n.t, later_dir.path()).await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    later.join_network(&link, "latenick").await.unwrap();
    poll_all(&[&n.alice, &later, &orca, &n.bob, &n.carol]).await;
    poll_all(&[&orca, &later]).await;
    let m = later.whois(n.net, "orcabot").await.unwrap();
    assert_eq!(m.bot.as_deref(), Some("CI results for jpod"));
    // Old members don't get the notice twice.
    let said = texts(&n.bob, &BufferId::Network(n.net)).await;
    assert_eq!(said.iter().filter(|t| *t == notice).count(), 1, "{said:?}");
}
