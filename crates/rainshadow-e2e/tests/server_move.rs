//! `/server move` (SPEC §6.7): a server that gets a new address (e.g. it moved behind HTTPS)
//! keeps its networks. The same in-process server is reached as `http://127.0.0.1:<port>` and
//! as `http://localhost:<port>`: two URLs, one server, both loopback so plain HTTP is allowed.

use std::time::Duration;

use rainshadow_core::{Client, ClientConfig, Event};
use rainshadow_server::{AppState, Clock, Db, ServerConfig, SystemClock};

struct Server {
    port: u16,
    create_link: String,
    _dir: tempfile::TempDir,
}

async fn start_server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("s.db").to_str().unwrap()).unwrap();
    let ticket = rainshadow_server::mint_ticket(&db, SystemClock.now()).unwrap();
    let state = AppState::new(db, ServerConfig::default(), SystemClock);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = format!("http://127.0.0.1:{port}");
    let create_link = rainshadow_proto::invite::CreateLink::new(&url, &ticket)
        .unwrap()
        .to_url();
    let app = rainshadow_server::router(state);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Server {
        port,
        create_link,
        _dir: dir,
    }
}

async fn client(dir: &std::path::Path) -> Client {
    let mut cfg = ClientConfig::new(dir.to_path_buf());
    cfg.poll_interval = Duration::from_millis(100);
    Client::open(cfg).await.unwrap()
}

async fn poll_clean(c: &Client) {
    for _ in 0..3 {
        for e in c.poll_once().await.unwrap() {
            if let Event::Error { text, .. } = &e {
                panic!("unexpected error event: {text}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn networks_follow_their_server_to_a_new_url() {
    let server = start_server().await;
    let other = start_server().await;
    let old = format!("http://127.0.0.1:{}", server.port);
    let new = format!("http://localhost:{}", server.port);

    let dir = tempfile::tempdir().unwrap();
    let alice = client(dir.path()).await;
    let net = alice
        .create_network(&server.create_link, "jpod", "tahlequah")
        .await
        .unwrap();
    let chan = alice.create_channel(net, "#kelp", false).await.unwrap();
    alice.send(&chan, "before the move", None).await.unwrap();
    poll_clean(&alice).await;

    // A different server doesn't know the network: refused, nothing changes.
    let wrong = format!("http://localhost:{}", other.port);
    let err = alice.move_server(&old, &wrong, false).await.unwrap_err().to_string();
    assert!(err.contains("doesn't know network jpod"), "{err}");
    assert_eq!(alice.networks().await[0].server_url, old);
    // Nothing on that URL: refused.
    let err = alice
        .move_server("http://127.0.0.1:1", &new, false)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("nothing uses"), "{err}");

    // The same server at its new URL: moved.
    assert_eq!(alice.move_server(&old, &new, false).await.unwrap(), 1);
    assert_eq!(alice.networks().await[0].server_url, new);
    let servers: Vec<String> = alice.servers().await.into_iter().map(|s| s.url).collect();
    assert_eq!(servers, vec![new.clone()]);

    // It keeps working there, and the move survives a restart.
    alice.send(&chan, "after the move", None).await.unwrap();
    poll_clean(&alice).await;
    let lines = alice.history(&chan, 10).await.unwrap();
    assert!(lines.iter().any(|l| l.text == "after the move"));
    alice.shutdown().await.unwrap();
    drop(alice);
    let alice = client(dir.path()).await;
    assert_eq!(alice.networks().await[0].server_url, new);
    poll_clean(&alice).await;
}

/// A network stored with a plain-HTTP LAN address (from before clients required HTTPS) must
/// not stop the client from opening or polling, and `/server move` must get it working again.
#[tokio::test(flavor = "multi_thread")]
async fn a_network_on_plain_http_can_be_moved_off_it() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let alice = client(dir.path()).await;
    let net = alice
        .create_network(&server.create_link, "jpod", "tahlequah")
        .await
        .unwrap();
    alice.create_channel(net, "#kelp", false).await.unwrap();
    alice.shutdown().await.unwrap();
    drop(alice);

    // As an older client left it: the server at a LAN address over plain HTTP.
    let lan = "http://10.255.255.1:7878";
    let state = dir.path().join("state.json");
    let s = std::fs::read_to_string(&state).unwrap();
    let old = format!("http://127.0.0.1:{}", server.port);
    assert!(s.contains(&old));
    std::fs::write(&state, s.replace(&old, lan)).unwrap();

    let alice = client(dir.path()).await;
    assert_eq!(alice.networks().await[0].server_url, lan);
    // Polling copes (that server is just unusable) rather than failing.
    let _ = alice.poll_once().await;

    let new = format!("http://localhost:{}", server.port);
    assert_eq!(alice.move_server(lan, &new, false).await.unwrap(), 1);
    let chan = alice.resolve_channel(net, "#kelp").await.unwrap();
    alice.send(&chan, "back in business", None).await.unwrap();
    poll_clean(&alice).await;
}
