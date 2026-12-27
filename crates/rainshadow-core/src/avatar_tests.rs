//! Avatars (SPEC §8.14): a picture set once shows for every member, for members who join
//! later, and never goes back to an older one. A child of `adversarial_tests` for its
//! harness.

use super::*;

/// A 300 × 200 PNG of one colour: normalized to a 200 px square.
fn picture(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(300, 200, image::Rgb(rgb)));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn avatar_of(c: &crate::Client, net: NetworkId, nick: &str) -> Option<String> {
    c.whois(net, nick).await.unwrap().avatar
}

#[tokio::test]
async fn an_avatar_shows_for_everyone_and_for_later_joiners() {
    let n = setup().await;
    assert!(avatar_of(&n.bob, n.net, "alicenick").await.is_none(), "the default to start with");

    n.alice.set_avatar(Some(picture([200, 30, 30]))).await.unwrap();
    let id = n.alice.my_avatar().await.expect("set");
    assert_eq!(avatar_of(&n.alice, n.net, "alicenick").await.as_deref(), Some(id.as_str()), "mine at once");
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    assert_eq!(avatar_of(&n.bob, n.net, "alicenick").await.as_deref(), Some(id.as_str()));
    let bytes = n.bob.avatar_image(&id).await.unwrap();
    assert_eq!(rainshadow_proto::avatar::check(&bytes), Some("image/jpeg"));
    assert_eq!(rainshadow_proto::files::image_dimensions(&bytes), Some((200, 200)));
    assert!(n.bob.avatar_image("../state.json").await.is_err());

    // Someone who joins later never saw it; alice says it again.
    let later_dir = tempfile::tempdir().unwrap();
    let later = client(&n.t, later_dir.path()).await;
    let link = n.alice.create_invite(n.net).await.unwrap();
    later.join_network(&link, "latenick").await.unwrap();
    poll_all(&[&n.alice, &later, &n.bob, &n.carol]).await;
    poll_all(&[&n.alice, &later]).await;
    assert_eq!(avatar_of(&later, n.net, "alicenick").await.as_deref(), Some(id.as_str()));

    // A new picture replaces it; clearing goes back to the default for everyone.
    n.alice.set_avatar(Some(picture([30, 30, 200]))).await.unwrap();
    let id2 = n.alice.my_avatar().await.unwrap();
    assert_ne!(id, id2);
    poll_all(&[&n.alice, &n.bob]).await;
    assert_eq!(avatar_of(&n.bob, n.net, "alicenick").await.as_deref(), Some(id2.as_str()));
    assert!(n.bob.avatar_image(&id).await.is_err(), "the old file is dropped");
    n.alice.set_avatar(None).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &later]).await;
    assert!(avatar_of(&n.bob, n.net, "alicenick").await.is_none());
    assert!(avatar_of(&later, n.net, "alicenick").await.is_none());
    assert!(n.alice.my_avatar().await.is_none());
}

#[tokio::test]
async fn an_older_or_bad_avatar_is_ignored() {
    let n = setup().await;
    n.alice.set_avatar(Some(picture([1, 2, 3]))).await.unwrap();
    poll_all(&[&n.alice, &n.bob]).await;
    let id = n.alice.my_avatar().await.unwrap();
    let alice = n.bob.whois(n.net, "alicenick").await.unwrap().id;
    let mut e = n.bob.inner.engine.lock().await;
    // An announcement with an older `set_ms` (a device that is behind) is ignored.
    let old = rainshadow_proto::avatar::Avatar { image: None, set_ms: 1 };
    e.apply_avatar(n.net, alice, old);
    assert_eq!(e.avatar_of(n.net, &alice).as_deref(), Some(id.as_str()));
    // A picture that fails the check is dropped, however new.
    let bad = rainshadow_proto::avatar::Avatar { image: Some(b"GIF89a\x10\0\x10\0".to_vec()), set_ms: u64::MAX };
    e.apply_avatar(n.net, alice, bad);
    assert_eq!(e.avatar_of(n.net, &alice).as_deref(), Some(id.as_str()));
}

/// A device linked after the picture was set gets it (mine and others'), and a picture set
/// on that device becomes mine on the first one too.
#[tokio::test]
async fn my_avatar_follows_me_across_devices() {
    let n = setup().await;
    n.alice.set_avatar(Some(picture([9, 9, 9]))).await.unwrap();
    n.bob.set_avatar(Some(picture([8, 8, 8]))).await.unwrap();
    poll_all(&[&n.alice, &n.bob, &n.carol]).await;
    let bob_id = n.bob.my_avatar().await.unwrap();

    let phone = n.dave().await;
    super::devices_tests::link_device(&n, &n.alice, &phone).await;
    let all = [&n.alice, &phone, &n.bob, &n.carol];
    super::devices_tests::settle(&all).await;
    assert_eq!(phone.my_avatar().await, n.alice.my_avatar().await, "mine, said again for the new device");
    assert_eq!(avatar_of(&phone, n.net, "bobnick").await.as_deref(), Some(bob_id.as_str()), "others' too");

    phone.set_avatar(Some(picture([7, 7, 7]))).await.unwrap();
    let new = phone.my_avatar().await.unwrap();
    super::devices_tests::settle(&all).await;
    assert_eq!(n.alice.my_avatar().await.as_deref(), Some(new.as_str()));
    // (Also: a member on two devices is still found by nick.)
    assert_eq!(avatar_of(&n.bob, n.net, "alicenick").await.as_deref(), Some(new.as_str()));
}
