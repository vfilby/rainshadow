//! Managing listed channels (SPEC §8.1a): rename, invite-only mode, sidebar groups.
//! Multi-client against a shared `MemTransport`.

use std::path::Path;
use std::sync::Arc;

use rainshadow_core::transport::{MemTransport, Transport};
use rainshadow_core::{BufferId, ChannelInfo, Client, ClientConfig, ClientError, Event, NetworkId};

fn cfg(t: Arc<dyn Transport>, dir: &Path) -> ClientConfig {
    let mut c = ClientConfig::new(dir.to_path_buf());
    c.transport_factory = Some(Arc::new(move |_url: &str, _tok: &str| t.clone()));
    c
}

async fn client(t: Arc<dyn Transport>, dir: &Path) -> Client {
    Client::open(cfg(t, dir)).await.unwrap()
}

/// Poll everyone a few times; returns all events, panicking on error events.
async fn poll(cs: &[&Client]) -> Vec<Event> {
    let mut all = Vec::new();
    for _ in 0..3 {
        for c in cs {
            for e in c.poll_once().await.unwrap() {
                if let Event::Error { text, .. } = &e {
                    panic!("unexpected error event: {text}");
                }
                all.push(e);
            }
        }
    }
    all
}

fn chan(net: NetworkId, name: &str) -> BufferId {
    BufferId::Channel { network: net, name: name.to_string() }
}

struct Net {
    t: Arc<MemTransport>,
    _dirs: Vec<tempfile::TempDir>,
    alice: Client,
    bob: Client,
    carol: Client,
    net: NetworkId,
}

impl Net {
    fn all(&self) -> [&Client; 3] {
        [&self.alice, &self.bob, &self.carol]
    }

    /// A new network member (invited by alice), not in any channel.
    async fn newcomer(&mut self, nick: &str) -> Client {
        let dir = tempfile::tempdir().unwrap();
        let c = client(self.t.clone(), dir.path()).await;
        self._dirs.push(dir);
        let link = self.alice.create_invite(self.net).await.unwrap();
        c.join_network(&link, nick).await.unwrap();
        self.alice.poll_once().await.unwrap();
        c.poll_once().await.unwrap();
        let mut all: Vec<&Client> = self.all().to_vec();
        all.push(&c);
        poll(&all).await;
        c
    }
}

/// alice (op) creates "fnet" and #general; bob and carol join it.
async fn setup() -> Net {
    let t = Arc::new(MemTransport::new());
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(t.clone(), dirs[0].path()).await;
    let bob = client(t.clone(), dirs[1].path()).await;
    let carol = client(t.clone(), dirs[2].path()).await;
    alice.add_server("http://mem.test:7878", "tok").await.unwrap();
    let net = alice.create_network(None, "fnet", "alice").await.unwrap();
    for (c, nick) in [(&bob, "bob"), (&carol, "carol")] {
        let link = alice.create_invite(net).await.unwrap();
        c.join_network(&link, nick).await.unwrap();
        alice.poll_once().await.unwrap();
        c.poll_once().await.unwrap();
    }
    poll(&[&alice, &bob, &carol]).await;
    alice.create_channel(net, "#general", false).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    bob.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    carol.join_channel(net, "#general").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    Net { t, _dirs: dirs, alice, bob, carol, net }
}

async fn listed(c: &Client, net: NetworkId, name: &str) -> Option<ChannelInfo> {
    c.list_channels(net).await.unwrap().into_iter().find(|i| i.name == name)
}

fn not_permitted<T: std::fmt::Debug>(r: Result<T, ClientError>) -> String {
    match r {
        Err(ClientError::NotPermitted(m)) => m,
        other => panic!("expected NotPermitted, got {other:?}"),
    }
}

#[tokio::test]
async fn rename_moves_buffer_history_and_directory_for_everyone() {
    let mut n = setup().await;
    let general = chan(n.net, "#general");
    let lobby = chan(n.net, "#lobby");
    n.bob.send(&general, "before the rename", None).await.unwrap();
    poll(&n.all()).await;

    // Only the creator or an op.
    let m = not_permitted(n.bob.rename_channel(&general, "#lobby").await);
    assert!(m.contains("creator or a network op"), "{m}");

    let b = n.alice.rename_channel(&general, "Lobby").await.unwrap();
    assert_eq!(b, lobby);
    let evs = poll(&n.all()).await;
    assert!(
        evs.iter().any(|e| matches!(e, Event::BufferRenamed { from, to } if *from == general && to.id == lobby)),
        "{evs:?}"
    );

    for c in n.all() {
        let ids: Vec<BufferId> = c.buffers().await.into_iter().map(|b| b.id).collect();
        assert!(ids.contains(&lobby) && !ids.contains(&general), "{ids:?}");
        let h = c.history(&lobby, 50).await.unwrap();
        assert!(h.iter().any(|l| l.text == "before the rename"), "history moved");
        assert!(h.iter().any(|l| l.text.contains("renamed #general to #lobby")));
        assert!(listed(c, n.net, "#lobby").await.unwrap().joined);
        assert!(listed(c, n.net, "#general").await.is_none());
    }

    // The channel keeps working under its new name.
    n.carol.send(&lobby, "after the rename", None).await.unwrap();
    poll(&n.all()).await;
    let h = n.alice.history(&lobby, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text == "after the rename"));

    // A newcomer learns the new name from the snapshot and can join it (the MLS label
    // still says #general) or be invited to it.
    let dave = n.newcomer("dave").await;
    assert!(listed(&dave, n.net, "#lobby").await.is_some());
    dave.join_channel(n.net, "#lobby").await.unwrap();
    let erin = n.newcomer("erin").await;
    n.bob.invite(&lobby, "erin").await.unwrap();
    let all = [&n.alice, &n.bob, &n.carol, &dave, &erin];
    poll(&all).await;
    assert_eq!(n.alice.names(&lobby).await.unwrap().len(), 5);
    assert!(erin.buffers().await.iter().any(|b| b.id == lobby));

    // The old name is free again.
    n.carol.create_channel(n.net, "#general", false).await.unwrap();
    poll(&all).await;
    assert!(listed(&n.alice, n.net, "#general").await.is_some());
    // ...and a rename onto a listed name is refused.
    let r = n.alice.rename_channel(&lobby, "#general").await;
    assert!(matches!(r, Err(ClientError::Invalid(_))), "{r:?}");
}

#[tokio::test]
async fn invite_only_blocks_self_join_but_not_invites() {
    let mut n = setup().await;
    let general = chan(n.net, "#general");
    let dave = n.newcomer("dave").await;

    let m = not_permitted(n.carol.set_channel_invite_only(&general, true).await);
    assert!(m.contains("creator or a network op"), "{m}");
    n.alice.set_channel_invite_only(&general, true).await.unwrap();
    let all = [&n.alice, &n.bob, &n.carol, &dave];
    poll(&all).await;

    for c in all {
        assert!(listed(c, n.net, "#general").await.unwrap().invite_only);
    }
    assert!(n.bob.buffers().await.iter().any(|b| b.id == general && b.invite_only));

    // Listed, but /join is refused.
    let m = not_permitted(dave.join_channel(n.net, "#general").await);
    assert!(m.contains("invite-only"), "{m}");

    // The channel still works after the rotation commit, and members can invite.
    n.bob.send(&general, "still here", None).await.unwrap();
    n.carol.invite(&general, "dave").await.unwrap();
    poll(&all).await;
    assert!(dave.buffers().await.iter().any(|b| b.id == general && b.invite_only));
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 4);
    let h = dave.history(&general, 50).await.unwrap();
    assert!(h.iter().any(|l| l.text.contains("invited you")), "{h:?}");

    // A later newcomer learns the mode from the inviter's meta snapshot.
    let erin = n.newcomer("erin").await;
    assert!(listed(&erin, n.net, "#general").await.unwrap().invite_only);
    assert!(erin.join_channel(n.net, "#general").await.is_err());

    // Open again: self-join works.
    n.alice.set_channel_invite_only(&general, false).await.unwrap();
    let all = [&n.alice, &n.bob, &n.carol, &dave, &erin];
    poll(&all).await;
    assert!(!listed(&erin, n.net, "#general").await.unwrap().invite_only);
    erin.join_channel(n.net, "#general").await.unwrap();
    poll(&all).await;
    assert_eq!(n.alice.names(&general).await.unwrap().len(), 5);
}

#[tokio::test]
async fn groups_are_shared_and_reach_newcomers() {
    let mut n = setup().await;
    let general = chan(n.net, "#general");

    let m = not_permitted(n.bob.set_channel_group(&general, Some("Social")).await);
    assert!(m.contains("creator or a network op"), "{m}");
    assert!(n.alice.set_channel_group(&general, Some(" ")).await.is_ok(), "blank = no group");
    assert!(n.alice.set_channel_group(&general, Some("bad\u{202e}name")).await.is_err());

    n.alice.set_channel_group(&general, Some("Social")).await.unwrap();
    poll(&n.all()).await;
    for c in n.all() {
        let b = c.buffers().await.into_iter().find(|b| b.id == general).unwrap();
        assert_eq!(b.group.as_deref(), Some("Social"));
        assert_eq!(listed(c, n.net, "#general").await.unwrap().group.as_deref(), Some("Social"));
    }
    assert!(listed(&n.alice, n.net, "#general").await.unwrap().can_manage);
    assert!(!listed(&n.bob, n.net, "#general").await.unwrap().can_manage);

    let dave = n.newcomer("dave").await;
    assert_eq!(listed(&dave, n.net, "#general").await.unwrap().group.as_deref(), Some("Social"));
    dave.join_channel(n.net, "#general").await.unwrap();
    assert_eq!(
        dave.buffers().await.into_iter().find(|b| b.id == general).unwrap().group.as_deref(),
        Some("Social")
    );

    n.alice.set_channel_group(&general, None).await.unwrap();
    poll(&[&n.alice, &n.bob, &n.carol, &dave]).await;
    assert_eq!(listed(&dave, n.net, "#general").await.unwrap().group, None);
}

#[tokio::test]
async fn ops_manage_others_channels_and_closed_ones_are_refused() {
    let n = setup().await;
    // carol creates #random; alice (op, not the creator) joins and manages it.
    let random = n.carol.create_channel(n.net, "#random", false).await.unwrap();
    poll(&n.all()).await;
    n.alice.join_channel(n.net, "#random").await.unwrap();
    poll(&n.all()).await;
    assert!(listed(&n.alice, n.net, "#random").await.unwrap().can_manage);
    n.alice.set_channel_group(&random, Some("Fun")).await.unwrap();
    let fun = n.alice.rename_channel(&random, "#fun").await.unwrap();
    poll(&n.all()).await;
    let ci = listed(&n.carol, n.net, "#fun").await.unwrap();
    assert!(ci.joined && ci.i_created && ci.can_manage);
    assert_eq!(ci.group.as_deref(), Some("Fun"));
    // The creator still holds kick rights after the rename (entry found by group ID).
    n.carol.kick(&fun, "alice", None).await.unwrap();
    poll(&n.all()).await;
    assert!(!n.alice.buffers().await.iter().any(|b| b.id == fun));

    // Closed channels have no directory entry to change.
    let secret = n.bob.create_channel(n.net, "#hush", true).await.unwrap();
    let m = not_permitted(n.bob.rename_channel(&secret, "#quiet").await);
    assert!(m.contains("closed"), "{m}");
}
