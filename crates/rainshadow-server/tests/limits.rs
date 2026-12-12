//! Connection-level limits on a real listener (SPEC §6.5): the request pools in `api.rs`
//! count requests, this counts connections.

use std::sync::Arc;
use std::time::Duration;

use rainshadow_server::{AppState, ConnectionLimit, Db, ManualClock, ServerConfig, router};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn serve(
    limit: ConnectionLimit,
) -> (
    std::net::SocketAddr,
    axum_server::Handle<std::net::SocketAddr>,
) {
    let state = AppState::new(
        Db::open(":memory:").unwrap(),
        ServerConfig::default(),
        Arc::new(ManualClock::new(1)),
    );
    let handle = axum_server::Handle::new();
    let server = axum_server::bind("127.0.0.1:0".parse().unwrap())
        .acceptor(limit)
        .handle(handle.clone());
    let app = router(state).into_make_service();
    tokio::spawn(async move { server.serve(app).await.unwrap() });
    let addr = handle.listening().await.expect("listening");
    (addr, handle)
}

async fn get_info(s: &mut TcpStream) -> String {
    s.write_all(b"GET /v2/info HTTP/1.1\r\nHost: t\r\nConnection: keep-alive\r\n\r\n")
        .await
        .unwrap();
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf))
        .await
        .expect("answer in time")
        .unwrap();
    String::from_utf8_lossy(&buf[..n]).to_string()
}

/// Beyond `--max-connections`, a new connection is closed at accept while the admitted ones
/// keep working, idle or not; closing one admits the next.
#[tokio::test]
async fn connections_past_the_cap_are_closed_at_accept() {
    let limit = ConnectionLimit::new(2);
    let (addr, handle) = serve(limit.clone()).await;

    let mut a = TcpStream::connect(addr).await.unwrap();
    let mut b = TcpStream::connect(addr).await.unwrap();
    // Idle connections count: neither has sent anything yet.
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(limit.available(), 0);

    let mut c = TcpStream::connect(addr).await.unwrap();
    let mut buf = [0u8; 16];
    let n = tokio::time::timeout(Duration::from_secs(5), c.read(&mut buf))
        .await
        .expect("the refused connection is closed promptly")
        .unwrap();
    assert_eq!(n, 0, "closed without a byte");
    assert_eq!(limit.refused(), 1);

    // The admitted ones are unaffected.
    assert!(get_info(&mut a).await.starts_with("HTTP/1.1 200"));
    assert!(get_info(&mut b).await.starts_with("HTTP/1.1 200"));

    // A permit comes back when a connection ends.
    drop(a);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(limit.available(), 1);
    let mut d = TcpStream::connect(addr).await.unwrap();
    assert!(get_info(&mut d).await.starts_with("HTTP/1.1 200"));

    handle.shutdown();
}
