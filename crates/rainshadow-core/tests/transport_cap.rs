//! A hostile or broken server can't make the client read an unbounded response body. Before
//! the fix every response was read to its end with `reqwest::Response::json`, so a server
//! answering the 2-second poll with gigabytes crashed the app at every launch.

use rainshadow_core::transport::{HttpTransport, Transport, TransportError};
use rainshadow_proto::ids::MailboxId;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A one-request HTTP/1.1 server on a random loopback port: answers with `head` and then
/// streams 1 MiB of filler at a time until the client hangs up.
async fn serve_once(head: &'static str, chunked: bool) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let mut got = Vec::new();
        loop {
            let n = s.read(&mut buf).await.unwrap();
            if n == 0 {
                return;
            }
            got.extend_from_slice(&buf[..n]);
            if got.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        if s.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        let filler = vec![b'x'; 1 << 20];
        let chunk_hdr = format!("{:x}\r\n", filler.len());
        loop {
            if chunked && s.write_all(chunk_hdr.as_bytes()).await.is_err() {
                return;
            }
            if s.write_all(&filler).await.is_err() {
                return;
            }
            if chunked && s.write_all(b"\r\n").await.is_err() {
                return;
            }
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn too_large(r: &Result<rainshadow_core::transport::FetchPage, TransportError>) -> bool {
    matches!(r, Err(TransportError::Protocol(m)) if m.contains("too large"))
}

#[tokio::test]
async fn a_declared_oversized_body_is_refused_before_reading_it() {
    let url = serve_once(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 1073741824\r\n\r\n",
        false,
    )
    .await;
    let t = HttpTransport::new(&url).unwrap();
    let r = t.fetch(&MailboxId([1; 32]), 0, 100).await;
    assert!(too_large(&r), "{r:?}");
}

#[tokio::test]
async fn a_streamed_oversized_body_is_cut_off() {
    let url = serve_once(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n",
        true,
    )
    .await;
    let t = HttpTransport::new(&url).unwrap();
    let r = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        t.fetch(&MailboxId([1; 32]), 0, 100),
    )
    .await
    .expect("gave up within the cap, not at the 30 s request timeout");
    assert!(too_large(&r), "{r:?}");
}
