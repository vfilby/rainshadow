//! My sidebar layout (SPEC §8.10). A child of `adversarial_tests` for its harness.

use super::devices_tests::{link_device, settle};
use super::*;

/// (section, title) of a network's channels, in sidebar order.
async fn sidebar(c: &crate::Client, net: NetworkId) -> Vec<(Option<String>, String)> {
    let mut chans: Vec<_> = c
        .buffers()
        .await
        .into_iter()
        .filter(|b| matches!(b.id, BufferId::Channel { network, .. } if network == net))
        .collect();
    let in_order = chans.clone();
    chans.sort_by_key(|b| b.sort);
    assert_eq!(
        chans.iter().map(|b| &b.id).collect::<Vec<_>>(),
        in_order.iter().map(|b| &b.id).collect::<Vec<_>>(),
        "buffers() comes out in sort order"
    );
    chans.into_iter().map(|b| (b.section, b.title)).collect()
}

fn s(section: Option<&str>, title: &str) -> (Option<String>, String) {
    (section.map(Into::into), title.into())
}

/// With no layout of mine, channels follow their shared groups (unnamed first, groups A to
/// Z, channels A to Z). Moving one makes my own layout; channels I never placed still land
/// by their shared group, and resetting goes back to it.
#[tokio::test]
async fn my_sections_sit_on_top_of_shared_groups() {
    let n = setup().await;
    let net = n.net;
    let mut ch = HashMap::new();
    for name in ["#pod", "#jpod", "#lpod", "#salmon"] {
        ch.insert(name, n.alice.create_channel(net, name, false).await.unwrap());
    }
    n.alice.set_channel_group(&ch["#jpod"], Some("Residents")).await.unwrap();
    n.alice.set_channel_group(&ch["#lpod"], Some("Residents")).await.unwrap();
    n.alice.set_channel_group(&ch["#salmon"], Some("Food")).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    assert_eq!(
        sidebar(&n.alice, net).await,
        vec![s(None, "#pod"), s(Some("Food"), "#salmon"), s(Some("Residents"), "#jpod"), s(Some("Residents"), "#lpod")]
    );

    // lpod above jpod, and #pod into a section of my own.
    n.alice.move_channel(&ch["#lpod"], "Residents", Some(&ch["#jpod"])).await.unwrap();
    n.alice.move_channel(&ch["#pod"], "Favourites", None).await.unwrap();
    n.alice.move_section(net, "Favourites", Some("Food")).await.unwrap();
    assert_eq!(
        sidebar(&n.alice, net).await,
        vec![s(Some("Favourites"), "#pod"), s(Some("Food"), "#salmon"), s(Some("Residents"), "#lpod"), s(Some("Residents"), "#jpod")]
    );
    // Nobody else sees it.
    assert_eq!(sidebar(&n.bob, net).await.len(), 0, "bob is in none of them");

    // A new channel in a shared group I have a section for lands there, last (group names
    // match whatever their case).
    let spod = n.alice.create_channel(net, "#spod", false).await.unwrap();
    n.alice.set_channel_group(&spod, Some("residents")).await.unwrap();
    assert_eq!(sidebar(&n.alice, net).await.last(), Some(&s(Some("Residents"), "#spod")));

    // Stepping: up past the start of a section goes into the one before.
    n.alice.step_channel(&ch["#salmon"], true).await.unwrap();
    assert_eq!(sidebar(&n.alice, net).await[..2], [s(Some("Favourites"), "#pod"), s(Some("Favourites"), "#salmon")]);
    n.alice.step_section(net, "Residents", true).await.unwrap();
    assert_eq!(sidebar(&n.alice, net).await[0], s(Some("Residents"), "#lpod"));

    // Renaming into another section's name merges them; "" is the unnamed one at the top.
    n.alice.rename_section(net, "Favourites", "").await.unwrap();
    assert_eq!(sidebar(&n.alice, net).await[..2], [s(None, "#pod"), s(None, "#salmon")]);
    assert!(n.alice.move_channel(&ch["#pod"], &"x".repeat(65), None).await.is_err());

    n.alice.reset_layout(net).await.unwrap();
    assert_eq!(
        sidebar(&n.alice, net).await,
        vec![
            s(None, "#pod"),
            s(Some("Food"), "#salmon"),
            s(Some("Residents"), "#jpod"),
            s(Some("Residents"), "#lpod"),
            s(Some("Residents"), "#spod"),
        ]
    );
}

/// My layout and network order reach my other devices, the newest wins, and a device
/// linked later gets them too.
#[tokio::test]
async fn my_layout_follows_me_to_my_devices() {
    let n = setup().await;
    let net = n.net;
    let a = n.alice.create_channel(net, "#a", false).await.unwrap();
    let b = n.alice.create_channel(net, "#b", false).await.unwrap();
    let pod = n.alice.create_network(&n.t.creation_link("http://mem.test:7878"), "pod", "alicenick").await.unwrap();
    n.alice.move_channel(&b, "Top", None).await.unwrap();
    n.alice.move_network(pod, Some(net)).await.unwrap();

    // Linked after the fact: it hears the layout when it joins my devices group.
    let phone = n.dave().await;
    link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    for _ in 0..3 {
        for c in &all {
            c.inner.engine.lock().await.offered.clear();
        }
        settle(&all).await;
    }
    assert_eq!(sidebar(&phone, net).await, vec![s(None, "#a"), s(Some("Top"), "#b")]);
    let order: Vec<NetworkId> = phone.networks().await.into_iter().map(|n| n.id).collect();
    assert_eq!(order, vec![pod, net], "pod first, as on the laptop");

    // A change on the phone reaches the laptop.
    phone.move_channel(&a, "Top", Some(&b)).await.unwrap();
    phone.step_network(pod, false).await.unwrap();
    settle(&all).await;
    assert_eq!(sidebar(&n.alice, net).await, vec![s(Some("Top"), "#a"), s(Some("Top"), "#b")]);
    let order: Vec<NetworkId> = n.alice.networks().await.into_iter().map(|n| n.id).collect();
    assert_eq!(order, vec![net, pod]);
    assert_eq!(n.alice.networks().await[1].sort, 1);

    // An older layout doesn't undo a newer one.
    {
        let mut e = n.alice.inner.engine.lock().await;
        e.apply_channel_layout(net, vec![], 1);
        e.apply_network_order(vec![pod.0], 1);
    }
    assert_eq!(sidebar(&n.alice, net).await, vec![s(Some("Top"), "#a"), s(Some("Top"), "#b")]);
    assert_eq!(n.alice.networks().await[0].id, net);
}

/// Regrouping one channel (shared groups) moves others in my sidebar: each one that moved
/// gets a `BufferUpdated`, so UIs that sort by `sort` never hold a stale place.
#[tokio::test]
async fn a_regroup_tells_the_ui_about_every_channel_that_moved() {
    let n = setup().await;
    let a = n.alice.create_channel(n.net, "#a", false).await.unwrap();
    let b = n.alice.create_channel(n.net, "#b", false).await.unwrap();
    n.alice.poll_once().await.unwrap();
    let mut rx = n.alice.subscribe();
    n.alice.set_channel_group(&a, Some("Later")).await.unwrap();
    let mut evs = Vec::new();
    while let Ok(e) = rx.try_recv() {
        evs.push(e);
    }
    let updated = |id: &BufferId| evs.iter().rev().find_map(|e| match e {
        Event::BufferUpdated(i) if &i.id == id => Some((i.section.clone(), i.sort)),
        _ => None,
    });
    assert_eq!(updated(&a), Some((Some("Later".into()), 1)));
    assert_eq!(updated(&b), Some((None, 0)), "#b moved up without being touched");
}
