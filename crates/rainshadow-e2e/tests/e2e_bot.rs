//! The bot gateway end to end (SPEC §8.13): a real `rainshadow-server` over HTTP, a person
//! (alice) and a bot, whose gateway serves its API over real HTTP.
//!
//! Checks that the bot is marked as one, that a bot program reads a message from the event
//! stream and answers in its thread, that the scope keeps a channel outside it out of
//! events, history and buffers, that the token and read-only mode are enforced, and that
//! forward mode signs each event and posts the answer.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::http::HeaderMap;
use rainshadow_bot::{Forward, Gateway, Scope};
use rainshadow_core::{BotActivity, BufferId, ChatLine, Client, ClientConfig, Event, LineKind, NetworkId};
use rainshadow_server::{AppState, Clock, Db, ServerConfig, SystemClock};
use serde_json::{Value, json};

const TOKEN: &str = "0123456789abcdef0123456789abcdef-orca";
const FWD_SECRET: &[u8] = b"forward-secret";

async fn start_server(dir: &Path) -> String {
    let db = Db::open(dir.join("rainshadow.db").to_str().unwrap()).unwrap();
    let ticket = rainshadow_server::mint_ticket(&db, SystemClock.now()).unwrap();
    let state = AppState::new(db, ServerConfig::default(), SystemClock);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let link = rainshadow_proto::invite::CreateLink::new(&url, &ticket).unwrap().to_url();
    tokio::spawn(async move { axum::serve(listener, rainshadow_server::router(state)).await.unwrap() });
    link
}

async fn client(dir: &Path, bot: Option<&str>) -> Client {
    let mut cfg = ClientConfig::new(dir.to_path_buf());
    cfg.poll_interval = Duration::from_millis(100);
    cfg.push_relays = vec![];
    cfg.bot = bot.map(Into::into);
    Client::open(cfg).await.unwrap()
}

async fn poll(cs: &[&Client]) {
    for _ in 0..3 {
        for c in cs {
            c.poll_once().await.unwrap();
        }
    }
}

/// alice's lines in `b` once `pred` holds for one of them (polling alice; the bot runs on
/// its own poller).
async fn wait_line(alice: &Client, b: &BufferId, pred: impl Fn(&ChatLine) -> bool) -> ChatLine {
    for _ in 0..100 {
        alice.poll_once().await.unwrap();
        if let Some(l) = alice.history(b, 200).await.unwrap().into_iter().find(|l| pred(l)) {
            return l;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no such line in {b:?}: {:?}", alice.history(b, 200).await.unwrap());
}

struct Setup {
    _dirs: Vec<tempfile::TempDir>,
    alice: Client,
    bot: Arc<Client>,
    net: NetworkId,
    ci: BufferId,
}

/// alice makes network "jpod" and listed channel #ci; the bot joins the network and is
/// invited to secret channels #inner and #outside.
async fn setup() -> Setup {
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let create = start_server(dirs[0].path()).await;
    let alice = client(dirs[1].path(), None).await;
    let bot = Arc::new(client(dirs[2].path(), Some("answers !ping")).await);
    let net = alice.create_network(&create, "jpod", "alicenick").await.unwrap();
    let inv = alice.create_invite(net).await.unwrap();
    bot.join_network(&inv, "orcabot").await.unwrap();
    poll(&[&alice, &bot]).await;
    let ci = alice.create_channel(net, "#ci", false).await.unwrap();
    let inner = alice.create_channel(net, "#inner", true).await.unwrap();
    let outside = alice.create_channel(net, "#outside", true).await.unwrap();
    alice.invite(&inner, "orcabot").await.unwrap();
    alice.invite(&outside, "orcabot").await.unwrap();
    poll(&[&alice, &bot]).await;
    Setup { _dirs: dirs, alice, bot, net, ci }
}

async fn serve(gw: Arc<Gateway>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, rainshadow_bot::router(gw, TOKEN.into())).await.unwrap() });
    url
}

/// The event stream's JSON objects, as they arrive.
async fn events(http: &reqwest::Client, url: &str) -> tokio::sync::mpsc::UnboundedReceiver<Value> {
    let mut resp = http.get(format!("{url}/v1/events")).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut buf = String::new();
        while let Ok(Some(chunk)) = resp.chunk().await {
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(i) = buf.find('\n') {
                let line = buf[..i].to_string();
                buf.drain(..=i);
                if let Some(d) = line.strip_prefix("data:") {
                    let _ = tx.send(serde_json::from_str(d.trim()).unwrap());
                }
            }
        }
    });
    rx
}

/// The next `line` event whose text is `text`.
async fn next_line(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Value>, text: &str, seen: &mut Vec<Value>) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let ev = tokio::time::timeout_at(deadline, rx.recv()).await.expect("event in time").unwrap();
        seen.push(ev.clone());
        if ev["event"]["type"] == "line" && ev["event"]["line"]["text"] == text {
            return ev["event"]["line"].clone();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bot_program_reads_and_answers_through_the_gateway() {
    let s = setup().await;
    // alice sees a bot.
    assert_eq!(s.alice.whois(s.net, "orcabot").await.unwrap().bot.as_deref(), Some("answers !ping"));

    let scope = Scope { channels: Some(vec!["#ci".into(), "#inner".into()]), ..Default::default() };
    let gw = Gateway::new(s.bot.clone(), scope).await;
    gw.spawn_pump();
    s.bot.start();
    let url = serve(gw).await;
    let http = reqwest::Client::new();

    // The token guards everything but /healthz.
    assert_eq!(http.get(format!("{url}/healthz")).send().await.unwrap().status().as_u16(), 200);
    assert_eq!(http.get(format!("{url}/v1/me")).send().await.unwrap().status().as_u16(), 401);
    let r = http.get(format!("{url}/v1/me")).bearer_auth("wrong").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 401);
    let me: Value = http.get(format!("{url}/v1/me")).bearer_auth(TOKEN).send().await.unwrap().json().await.unwrap();
    assert_eq!(me["networks"][0]["name"], "jpod");

    // Only channels in scope are listed; #outside isn't.
    let bufs: Value = http.get(format!("{url}/v1/buffers")).bearer_auth(TOKEN).send().await.unwrap().json().await.unwrap();
    let titles: Vec<&str> = bufs.as_array().unwrap().iter().map(|b| b["title"].as_str().unwrap()).collect();
    assert!(titles.iter().any(|t| t.starts_with("#inner~")), "{titles:?}");
    assert!(!titles.iter().any(|t| t.starts_with("#outside")), "{titles:?}");
    let outside = bufs.as_array().unwrap().iter().find(|b| b["title"].as_str().unwrap().starts_with("#outside"));
    assert!(outside.is_none());

    // Joining a listed channel in scope works; one out of scope is refused before joining.
    let ci: Value = http
        .post(format!("{url}/v1/join"))
        .bearer_auth(TOKEN)
        .json(&json!({"name": "#ci"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ci["kind"], "channel");
    let r = http.post(format!("{url}/v1/join")).bearer_auth(TOKEN).json(&json!({"name": "#other"})).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
    wait_line(&s.alice, &s.ci, |l| l.text.starts_with("orcabot (bot) has joined #ci")).await;

    // alice says !ping; the bot program sees it on the stream and answers in its thread.
    let mut rx = events(&http, &url).await;
    let mut seen = Vec::new();
    s.alice.send(&s.ci, "!ping", None).await.unwrap();
    let ping = next_line(&mut rx, "!ping", &mut seen).await;
    assert_eq!(ping["nick"], "alicenick");
    assert_eq!(ping["mine"], false);
    let r: Value = http
        .post(format!("{url}/v1/send"))
        .bearer_auth(TOKEN)
        .json(&json!({"buffer": ping["buffer"], "text": "pong", "reply_to": ping["id"]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["id"].as_str().unwrap().len(), 64);
    let pong = wait_line(&s.alice, &s.ci, |l| l.text == "pong").await;
    assert_eq!(pong.nick, "orcabot");
    assert_eq!(pong.reply_to.map(|m| m.to_hex()).as_deref(), ping["id"].as_str());

    // History reads back both.
    let page: Value = http
        .post(format!("{url}/v1/history"))
        .bearer_auth(TOKEN)
        .json(&json!({"buffer": ping["buffer"], "limit": 10}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let texts: Vec<&str> = page["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap()).collect();
    assert!(texts.contains(&"!ping") && texts.contains(&"pong"), "{texts:?}");

    // A message in #outside never reaches the stream, and its history is refused.
    let a_outside = s.alice.resolve_channel(s.net, "#outside").await.unwrap();
    s.alice.send(&a_outside, "kelp forest coordinates", None).await.unwrap();
    s.alice.send(&s.ci, "after", None).await.unwrap();
    next_line(&mut rx, "after", &mut seen).await;
    assert!(
        !seen.iter().any(|e| e.to_string().contains("kelp forest")),
        "out-of-scope message leaked: {seen:?}"
    );
    let b_outside = s.bot.resolve_channel(s.net, "#outside").await.unwrap();
    // The gateway did read it: the scope limits the API, not what the bot decrypts.
    let bot_saw = s.bot.history(&b_outside, 50).await.unwrap();
    assert!(bot_saw.iter().any(|l| l.text == "kelp forest coordinates"), "{bot_saw:?}");
    let r = http
        .post(format!("{url}/v1/history"))
        .bearer_auth(TOKEN)
        .json(&json!({"buffer": rainshadow_dto::BufferRef::from(&b_outside)}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    // Event IDs count up, so a reconnecting program can resume.
    let ids: Vec<u64> = seen.iter().filter_map(|e| e["id"].as_u64()).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{ids:?}");

    s.bot.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn read_only_gateways_refuse_to_send() {
    let s = setup().await;
    let gw = Gateway::new(s.bot.clone(), Scope { read_only: true, ..Default::default() }).await;
    gw.spawn_pump();
    let url = serve(gw).await;
    let http = reqwest::Client::new();
    let inner = s.bot.resolve_channel(s.net, "#inner").await.unwrap();
    let r = http
        .post(format!("{url}/v1/send"))
        .bearer_auth(TOKEN)
        .json(&json!({"buffer": rainshadow_dto::BufferRef::from(&inner), "text": "hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    let err: Value = r.json().await.unwrap();
    assert_eq!(err["kind"], "read_only");
    // Reading still works.
    let r = http
        .post(format!("{url}/v1/members"))
        .bearer_auth(TOKEN)
        .json(&json!({"buffer": rainshadow_dto::BufferRef::from(&inner)}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let ms: Value = r.json().await.unwrap();
    assert!(ms.as_array().unwrap().iter().any(|m| m["nick"] == "orcabot" && m["bot"] == "answers !ping"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forward_mode_signs_events_and_posts_the_answer() {
    let s = setup().await;
    s.bot.join_channel(s.net, "#ci").await.unwrap();
    poll(&[&s.alice, &s.bot]).await;

    // The bot program: checks the signature, answers !ping in its thread.
    let got: Arc<Mutex<Vec<Value>>> = Arc::default();
    let g = got.clone();
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |headers: HeaderMap, body: Bytes| {
            let g = g.clone();
            async move {
                let ts: u64 = headers["x-rainshadow-timestamp"].to_str().unwrap().parse().unwrap();
                let sig = headers["x-rainshadow-signature"].to_str().unwrap();
                if sig != rainshadow_bot::sign(FWD_SECRET, ts, &body) {
                    return (axum::http::StatusCode::UNAUTHORIZED, String::new());
                }
                let v: Value = serde_json::from_slice(&body).unwrap();
                g.lock().unwrap().push(v.clone());
                if v["event"]["type"] == "line" && v["event"]["line"]["text"] == "!ping" {
                    return (axum::http::StatusCode::OK, json!({"text": "pong", "thread": true}).to_string());
                }
                (axum::http::StatusCode::NO_CONTENT, String::new())
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let gw = Gateway::new(s.bot.clone(), Scope::default()).await;
    gw.spawn_pump();
    rainshadow_bot::forward(gw, Forward { url: hook, secret: zeroize::Zeroizing::new(FWD_SECRET.to_vec()), status: false });
    s.bot.start();

    let ping = s.alice.send(&s.ci, "!ping", None).await.unwrap();
    let pong = wait_line(&s.alice, &s.ci, |l| l.text == "pong").await;
    assert_eq!(pong.reply_to, Some(ping));
    assert_eq!(pong.kind, LineKind::Privmsg);
    // The bot's own answer isn't forwarded back to it.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let got = got.lock().unwrap().clone();
    assert!(got.iter().any(|v| v["event"]["line"]["text"] == "!ping"));
    assert!(!got.iter().any(|v| v["event"]["type"] == "line" && v["event"]["line"]["text"] == "pong"), "{got:?}");
    s.bot.shutdown().await.unwrap();
}

/// alice's activity events until one matches `pred` (polling alice).
async fn wait_activity(alice: &Client, pred: impl Fn(&BotActivity) -> bool) -> Vec<BotActivity> {
    let mut seen = Vec::new();
    for _ in 0..100 {
        for e in alice.poll_once().await.unwrap() {
            if let Event::Activity(a) = e {
                let hit = pred(&a);
                seen.push(a);
                if hit {
                    return seen;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no such activity: {seen:?}");
}

async fn post(http: &reqwest::Client, url: &str, route: &str, body: Value) -> (u16, Value) {
    let r = http.post(format!("{url}{route}")).bearer_auth(TOKEN).json(&body).send().await.unwrap();
    let code = r.status().as_u16();
    (code, r.json().await.unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn status_shows_the_bot_working_until_it_answers() {
    let s = setup().await;
    s.bot.join_channel(s.net, "#ci").await.unwrap();
    poll(&[&s.alice, &s.bot]).await;
    let gw = Gateway::new(s.bot.clone(), Scope::default()).await;
    gw.spawn_pump();
    s.bot.start();
    let url = serve(gw).await;
    let http = reqwest::Client::new();
    let ci = rainshadow_dto::BufferRef::from(&s.bot.resolve_channel(s.net, "#ci").await.unwrap());
    let root = s.alice.send(&s.ci, "orcabot: build status?", None).await.unwrap();

    // Thinking, in alice's thread.
    let (code, body) = post(&http, &url, "/v1/status", json!({"buffer": ci, "text": "", "thread": root.to_hex()})).await;
    assert_eq!((code, body), (200, json!({})));
    let seen = wait_activity(&s.alice, |a| a.text.is_some()).await;
    let a = seen.last().unwrap();
    assert_eq!((a.buffer.clone(), a.nick.as_str(), a.text.as_deref(), a.thread), (s.ci.clone(), "orcabot", Some(""), Some(root)));

    // A burst: answered at once, coalesced, and the latest goes out after the gap.
    for t in ["reading logs", "checking CI", "searching email"] {
        let (code, _) = post(&http, &url, "/v1/status", json!({"buffer": ci, "text": t})).await;
        assert_eq!(code, 200);
    }
    let seen = wait_activity(&s.alice, |a| a.text.as_deref() == Some("searching email")).await;
    assert!(!seen.iter().any(|a| a.text.as_deref() == Some("checking CI")), "coalesced: {seen:?}");

    // The answer clears it, for alice, without a clear from the program.
    let (code, _) = post(&http, &url, "/v1/send", json!({"buffer": ci, "text": "green", "reply_to": root.to_hex()})).await;
    assert_eq!(code, 200);
    wait_activity(&s.alice, |a| a.text.is_none()).await;
    assert!(s.alice.activity(&s.ci).await.is_empty());
    // Nothing of it reached history.
    let lines = s.alice.history(&s.ci, 100).await.unwrap();
    assert!(!lines.iter().any(|l| l.text.contains("searching")), "{lines:?}");

    // Errors: the existing shape.
    let net = json!({"kind": "network", "network": rainshadow_dto::network_to_str(&s.net)});
    let (code, body) = post(&http, &url, "/v1/status", json!({"buffer": net, "text": ""})).await;
    assert_eq!((code, body["kind"].as_str()), (400, Some("invalid")));
    let (code, body) = post(&http, &url, "/v1/status", json!({"buffer": ci, "text": "x".repeat(65)})).await;
    assert_eq!((code, body["kind"].as_str()), (400, Some("invalid")));
    let (code, _) = post(&http, &url, "/v1/status", json!({"buffer": ci, "text": "", "thread": "abc"})).await;
    assert_eq!(code, 400);
    let r = http.post(format!("{url}/v1/status")).json(&json!({"buffer": ci, "text": ""})).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 401);
    // A clear always goes through.
    let (code, _) = post(&http, &url, "/v1/status", json!({"buffer": ci, "text": null})).await;
    assert_eq!(code, 200);
    s.bot.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn status_follows_the_scope_and_other_bots_activity_stays_out_of_events() {
    let s = setup().await;
    // A read-only gateway refuses it; one scoped to #inner refuses #outside.
    let gw = Gateway::new(s.bot.clone(), Scope { read_only: true, ..Default::default() }).await;
    let url = serve(gw).await;
    let http = reqwest::Client::new();
    let inner = rainshadow_dto::BufferRef::from(&s.bot.resolve_channel(s.net, "#inner").await.unwrap());
    let outside = rainshadow_dto::BufferRef::from(&s.bot.resolve_channel(s.net, "#outside").await.unwrap());
    // The same answers /v1/send gives, a clear included.
    for (route, body) in [("/v1/status", json!({"buffer": inner, "text": ""})), ("/v1/status", json!({"buffer": inner, "text": null})), ("/v1/send", json!({"buffer": inner, "text": "hi"}))] {
        let (code, b) = post(&http, &url, route, body).await;
        assert_eq!((code, b["kind"].as_str()), (403, Some("read_only")), "{route}");
    }
    let gw = Gateway::new(s.bot.clone(), Scope { channels: Some(vec!["#inner".into()]), ..Default::default() }).await;
    gw.spawn_pump();
    s.bot.start();
    let url = serve(gw).await;
    for (route, body) in [("/v1/status", json!({"buffer": outside, "text": ""})), ("/v1/status", json!({"buffer": outside, "text": null})), ("/v1/send", json!({"buffer": outside, "text": "hi"}))] {
        let (code, b) = post(&http, &url, route, body).await;
        assert_eq!((code, b["kind"].as_str()), (403, Some("out_of_scope")), "{route}");
    }

    // Another bot in #inner says it's thinking: this gateway's stream doesn't pass it on.
    let dir = tempfile::tempdir().unwrap();
    let kelp = client(dir.path(), Some("other bot")).await;
    let inv = s.alice.create_invite(s.net).await.unwrap();
    kelp.join_network(&inv, "kelpbot").await.unwrap();
    poll(&[&s.alice, &kelp]).await;
    let a_inner = s.alice.resolve_channel(s.net, "#inner").await.unwrap();
    s.alice.invite(&a_inner, "kelpbot").await.unwrap();
    poll(&[&s.alice, &kelp]).await;
    let mut rx = events(&http, &url).await;
    let k_inner = kelp.resolve_channel(s.net, "#inner").await.unwrap();
    poll(&[&kelp]).await;
    assert!(kelp.set_activity(&k_inner, Some("kelp thinking"), None).await.unwrap());
    wait_activity(&s.alice, |a| a.text.as_deref() == Some("kelp thinking")).await;
    // The bot's client got it too (it is a member); the API leaves it out.
    let mut saw = false;
    for _ in 0..60 {
        if s.bot.activity(&s.bot.resolve_channel(s.net, "#inner").await.unwrap()).await.iter().any(|a| a.nick == "kelpbot") {
            saw = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(saw, "the bot's client heard kelpbot");
    s.alice.send(&a_inner, "after", None).await.unwrap();
    let mut seen = Vec::new();
    next_line(&mut rx, "after", &mut seen).await;
    assert!(!seen.iter().any(|e| e["event"]["type"] == "activity"), "{seen:?}");
    s.bot.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forward_status_thinks_while_the_program_works() {
    let s = setup().await;
    s.bot.join_channel(s.net, "#ci").await.unwrap();
    poll(&[&s.alice, &s.bot]).await;
    // A slow program: answers "!slow", says nothing to "!quiet".
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |body: Bytes| async move {
            let v: Value = serde_json::from_slice(&body).unwrap();
            let text = v["event"]["line"]["text"].as_str().unwrap_or("").to_string();
            if text.starts_with('!') {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
            if text == "!slow" {
                return (axum::http::StatusCode::OK, json!({"text": "done"}).to_string());
            }
            (axum::http::StatusCode::NO_CONTENT, String::new())
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gw = Gateway::new(s.bot.clone(), Scope::default()).await;
    gw.spawn_pump();
    rainshadow_bot::forward(gw, Forward { url: hook, secret: zeroize::Zeroizing::new(FWD_SECRET.to_vec()), status: true });
    s.bot.start();

    s.alice.send(&s.ci, "!slow", None).await.unwrap();
    let seen = wait_activity(&s.alice, |a| a.text.is_some()).await;
    assert_eq!(seen.last().unwrap().text.as_deref(), Some(""));
    // The answer clears it (wait_line polls the clear away with the line).
    wait_line(&s.alice, &s.ci, |l| l.text == "done").await;
    assert!(s.alice.activity(&s.ci).await.is_empty());

    // No answer: the gateway clears it itself.
    s.alice.send(&s.ci, "!quiet", None).await.unwrap();
    wait_activity(&s.alice, |a| a.text.is_some()).await;
    wait_activity(&s.alice, |a| a.text.is_none()).await;
    s.bot.shutdown().await.unwrap();
}

/// SPEC §8.13, §8.14: `PUT /v1/avatar` gives the bot a picture members see, `DELETE` takes it
/// back, and a read-only gateway refuses both.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_bot_api_sets_and_clears_its_picture() {
    let s = setup().await;
    let png = {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(400, 300, image::Rgb([20, 40, 60])));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let http = reqwest::Client::new();
    let ro = serve(Gateway::new(s.bot.clone(), Scope { read_only: true, ..Default::default() }).await).await;
    let r = http.put(format!("{ro}/v1/avatar")).bearer_auth(TOKEN).body(png.clone()).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 403);

    let url = serve(Gateway::new(s.bot.clone(), Scope::default()).await).await;
    let r = http.put(format!("{url}/v1/avatar")).body(png.clone()).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 401, "needs the token");
    let r = http.put(format!("{url}/v1/avatar")).bearer_auth(TOKEN).body(b"not a picture".to_vec()).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 400);
    let r = http.put(format!("{url}/v1/avatar")).bearer_auth(TOKEN).body(png).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let id = r.json::<Value>().await.unwrap()["avatar"].as_str().unwrap().to_string();
    poll(&[&s.bot, &s.alice]).await;
    let m = s.alice.whois(s.net, "orcabot").await.unwrap();
    assert_eq!(m.avatar.as_deref(), Some(id.as_str()));
    let bytes = s.alice.avatar_image(&id).await.unwrap();
    assert_eq!(rainshadow_proto::files::image_dimensions(&bytes), Some((256, 256)));

    let r = http.delete(format!("{url}/v1/avatar")).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    poll(&[&s.bot, &s.alice]).await;
    assert!(s.alice.whois(s.net, "orcabot").await.unwrap().avatar.is_none());
    s.bot.shutdown().await.unwrap();
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bot_program_shares_and_fetches_files() {
    let s = setup().await;
    s.bot.join_channel(s.net, "#ci").await.unwrap();
    poll(&[&s.alice, &s.bot]).await;
    let gw = Gateway::new(s.bot.clone(), Scope::default()).await;
    gw.spawn_pump();
    s.bot.start();
    let url = serve(gw).await;
    let http = reqwest::Client::new();
    let ci = rainshadow_dto::BufferRef::from(&s.ci);

    // The bot shares a picture with a caption; alice gets the same bytes.
    let png = b"\x89PNG\r\n\x1a\nnot really a picture, but orca-shaped".to_vec();
    let (code, r) = post(
        &http,
        &url,
        "/v1/file",
        json!({"buffer": ci, "name": "ski_tuning_preview.png", "data": b64(&png), "caption": "good to print?"}),
    )
    .await;
    assert_eq!(code, 200, "{r}");
    let line = wait_line(&s.alice, &s.ci, |l| l.file.is_some()).await;
    assert_eq!(line.id.unwrap().to_hex(), r["id"].as_str().unwrap());
    assert_eq!(line.text, "good to print?");
    assert_eq!(line.file.as_ref().unwrap().name, "ski_tuning_preview.png");
    assert_eq!(s.alice.fetch_file(&s.ci, line.id.unwrap()).await.unwrap(), png);

    // alice shares one; the bot program fetches its bytes.
    let id = s.alice.send_file_bytes(&s.ci, "pods.txt", b"jpod, lpod".to_vec(), "", None).await.unwrap();
    for _ in 0..50 {
        if s.bot.file_info(&s.ci, id).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let r = http
        .post(format!("{url}/v1/file/get"))
        .bearer_auth(TOKEN)
        .json(&json!({"buffer": ci, "id": id.to_hex()}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert!(r.headers()["content-type"].to_str().unwrap().starts_with("text/plain"));
    assert_eq!(&r.bytes().await.unwrap()[..], b"jpod, lpod");

    // Bad input is a 400, not a 500.
    let (code, _) = post(&http, &url, "/v1/file", json!({"buffer": ci, "name": "x", "data": "!!"})).await;
    assert_eq!(code, 400);

    // With no_files (or read-only) the file routes are refused.
    let nf = serve(Gateway::new(s.bot.clone(), Scope { no_files: true, ..Default::default() }).await).await;
    let (code, err) = post(&http, &nf, "/v1/file", json!({"buffer": ci, "name": "a.txt", "data": b64(b"a")})).await;
    assert_eq!((code, err["kind"].as_str()), (403, Some("no_files")));
    let (code, err) = post(&http, &nf, "/v1/file/get", json!({"buffer": ci, "id": id.to_hex()})).await;
    assert_eq!((code, err["kind"].as_str()), (403, Some("no_files")));
    let me: Value = http.get(format!("{nf}/v1/me")).bearer_auth(TOKEN).send().await.unwrap().json().await.unwrap();
    assert_eq!(me["files"], false);
    let ro = serve(Gateway::new(s.bot.clone(), Scope { read_only: true, ..Default::default() }).await).await;
    let (code, _) = post(&http, &ro, "/v1/file", json!({"buffer": ci, "name": "a.txt", "data": b64(b"a")})).await;
    assert_eq!(code, 403);
    s.bot.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forward_mode_answers_with_a_file() {
    let s = setup().await;
    s.bot.join_channel(s.net, "#ci").await.unwrap();
    poll(&[&s.alice, &s.bot]).await;
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |body: Bytes| async move {
            let v: Value = serde_json::from_slice(&body).unwrap();
            if v["event"]["type"] == "line" && v["event"]["line"]["text"] == "!label" {
                let files = json!([{"name": "label.png", "data": b64(b"label bytes")}]);
                return (axum::http::StatusCode::OK, json!({"text": "preview", "thread": true, "files": files}).to_string());
            }
            (axum::http::StatusCode::NO_CONTENT, String::new())
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gw = Gateway::new(s.bot.clone(), Scope::default()).await;
    gw.spawn_pump();
    rainshadow_bot::forward(gw, Forward { url: hook, secret: zeroize::Zeroizing::new(FWD_SECRET.to_vec()), status: false });
    s.bot.start();

    let ask = s.alice.send(&s.ci, "!label", None).await.unwrap();
    // One message: the file, with the text as its caption, in the thread.
    let line = wait_line(&s.alice, &s.ci, |l| l.file.is_some()).await;
    assert_eq!(line.text, "preview");
    assert_eq!(line.reply_to, Some(ask));
    assert_eq!(s.alice.fetch_file(&s.ci, line.id.unwrap()).await.unwrap(), b"label bytes");
    let lines = s.alice.history(&s.ci, 200).await.unwrap();
    assert!(!lines.iter().any(|l| l.text == "preview" && l.file.is_none()), "no separate text message");
    s.bot.shutdown().await.unwrap();
}
