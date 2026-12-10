//! A headless second user for the iOS UI test (apps/rainshadow-ios/scripts/e2e.sh): waits
//! for an invite link in a file, joins as `blackberry`, joins `#general`, waits for a line, answers
//! it, then reacts to it and keeps running until killed.
//!
//!   cargo run --release -p rainshadow-ffi --example peer -- <data dir> <invite file> [expect] [reply]

use std::path::PathBuf;
use std::time::Duration;

use rainshadow_core::{BufferId, Client, ClientConfig, Event};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("data dir"));
    let invite_file = PathBuf::from(args.next().expect("invite file"));
    let expect = args.next().unwrap_or_else(|| "hello from the shallows".into());
    let reply = args.next().unwrap_or_else(|| "hello from blackberry".into());

    let link = loop {
        if let Ok(s) = std::fs::read_to_string(&invite_file)
            && s.trim().starts_with("rainshadow://")
        {
            break s.trim().to_string();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    println!("peer: got invite");

    let mut cfg = ClientConfig::new(dir);
    cfg.poll_interval = Duration::from_millis(300);
    let c = Client::open(cfg).await.expect("open");
    let mut rx = c.subscribe();
    c.start();
    c.join_network(&link, "blackberry").await.expect("join");
    let net = loop {
        if let Ok(Event::NetworkJoined(n)) = rx.recv().await {
            break n.id;
        }
    };
    println!("peer: joined network");
    let chan = loop {
        match c.join_channel(net, "#general").await {
            Ok(b) => break b,
            Err(e) => {
                println!("peer: #general not there yet ({e})");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    };
    println!("peer: joined #general");
    let line = loop {
        match rx.recv().await {
            Ok(Event::Line(l)) if l.text == expect && !l.mine => break l,
            Ok(_) => {}
            Err(e) => println!("peer: {e}"),
        }
    };
    println!("peer: saw {:?} from {}", line.text, line.nick);
    c.send(&chan, &reply, None).await.expect("send");
    if let Some(id) = line.id {
        let _ = c.react(&chan, id, "🌊", false).await;
    }
    println!("peer: replied");
    if let BufferId::Channel { .. } = chan {
        loop {
            if let Ok(Event::Line(l)) = rx.recv().await
                && !l.mine
            {
                println!("peer: line {:?}", l.text);
            }
        }
    }
}
