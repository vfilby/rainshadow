//! End-to-end: a real `rainshadow-server` (in-process, SQLite file, real HTTP on an ephemeral
//! port) and three `rainshadow-core` clients using the default `HttpTransport`.
//!
//! After the scenario, every row and column of the server's SQLite database is scanned for
//! plaintext metadata (nicks, channel/network names, message text, member IDs, fingerprints)
//! in UTF-8, UTF-16LE/BE, hex and base64 (standard + url-safe, all three alignments).
//!
//! bob encrypts his data dir at rest before doing anything and carol halfway through
//! (SPEC §9.1); their data dirs (contents and file names) get the same scan, plus the
//! network secret and write key.
//!
//! The network is created from a ticket the server minted (SPEC §7.1); alice later kicks dave
//! from the network, which rotates the network secret and write key (§7.4) while everyone
//! keeps talking. The DB scan also checks that objects are stored only under their scoped
//! IDs, never their inner ones (§6.1).

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use rainshadow_core::atrest;
use rainshadow_core::{BufferId, ChatLine, Client, ClientConfig, Event, LineKind, NetworkId};
use rainshadow_server::{AppState, Clock, Db, ServerConfig, SystemClock};

// Distinctive plaintext that must never reach the server in the clear.
const NETWORK: &str = "kpod-network";
const ALICE: &str = "tahlequahnick";
const BOB: &str = "blackberrynick";
const CAROL: &str = "rufflesnick";
const OPEN_CHAN: &str = "#kelphollow";
const SECRET_CHAN: &str = "#secretoffshore";
const TOPIC: &str = "salmon run past the third reef";
const MSG_ROOT: &str = "the orca surfaces at midnight";
const MSG_REPLY: &str = "acknowledged in the thread";
const MSG_EDIT: &str = "the pod surfaces at dawn instead";
const MSG_SECRET: &str = "offshore coordinates are classified";
const SECRET_TOPIC: &str = "only the inner circle reads this";
const MSG_QUERY: &str = "private word between orcas";
const MSG_ACTION: &str = "spyhops above the kelp";
const MSG_AFTER_PART: &str = "still here after carol left";
const MSG_RESTART: &str = "alice is back after a restart";
const PART_REASON: &str = "heading out to sea for the winter";
const MSG_AFTER_KICK: &str = "the pod is smaller now";

struct Server {
    url: String,
    /// A creation link for one network (SPEC §7.1).
    create_link: String,
    db_path: PathBuf,
    _dir: tempfile::TempDir,
    task: tokio::task::JoinHandle<()>,
}

async fn start_server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("rainshadow.db");
    let db = Db::open(db_path.to_str().unwrap()).unwrap();
    let ticket = rainshadow_server::mint_ticket(&db, SystemClock.now()).unwrap();
    let state = AppState::new(
        db,
        ServerConfig {
            ttl_secs: rainshadow_server::DEFAULT_TTL_SECS,
            network_idle_days: rainshadow_server::DEFAULT_NETWORK_IDLE_DAYS,
            debug_log_ids: false,
            ..Default::default()
        },
        SystemClock,
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}");
    let create_link = rainshadow_proto::invite::CreateLink::new(&url, &ticket).unwrap().to_url();
    let app = rainshadow_server::router(state);
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Server {
        url,
        create_link,
        db_path,
        _dir: dir,
        task,
    }
}

const PASSCODE: &str = "whistle, says the passcode";

async fn client(dir: &Path) -> Client {
    let mut cfg = ClientConfig::new(dir.to_path_buf());
    cfg.poll_interval = Duration::from_millis(100);
    if atrest::inspect(dir).unwrap().is_encrypted() {
        cfg.data_key = Some(atrest::unlock(dir, PASSCODE).unwrap());
    }
    Client::open(cfg).await.unwrap()
}

/// A few rounds of polling everyone; any background error fails the test.
async fn poll(cs: &[&Client]) {
    for _ in 0..3 {
        for c in cs {
            for e in c.poll_once().await.unwrap() {
                if let Event::Error { text, .. } = &e {
                    panic!("unexpected error event: {text}");
                }
            }
        }
    }
}

fn texts(lines: &[ChatLine]) -> Vec<String> {
    lines
        .iter()
        .filter(|l| l.kind != LineKind::Notice)
        .map(|l| format!("{}: {}", l.nick, l.text))
        .collect()
}

/// `c`'s buffer for a channel typed as `name` (`#name` or `#name~tag`).
async fn chan(c: &Client, net: NetworkId, name: &str) -> BufferId {
    c.resolve_channel(net, name).await.unwrap()
}

async fn nicks(c: &Client, b: &BufferId) -> Vec<String> {
    let mut v: Vec<String> = c
        .names(b)
        .await
        .unwrap()
        .into_iter()
        .map(|m| format!("{}{}", if m.op { "@" } else { "" }, m.nick))
        .collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_flow_over_http_leaks_no_plaintext() {
    let server = start_server().await;
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(dirs[0].path()).await;
    let bob = client(dirs[1].path()).await;
    let carol = client(dirs[2].path()).await;
    // bob encrypts his (still empty) data dir first; carol does later, mid-conversation.
    bob.enable_encryption(PASSCODE).await.unwrap();

    // --- network create from the owner's ticket -------------------------------------------
    let net = alice.create_network(&server.create_link, NETWORK, ALICE).await.unwrap();
    assert_eq!(alice.servers().await[0].url, server.url);
    let again = alice.create_network(&server.create_link, "second-net", ALICE).await;
    assert!(again.is_err(), "tickets are single use: {again:?}");

    // --- invite -> join (two joiners; joiners learn the server from the link) -------
    for (c, nick) in [(&bob, BOB), (&carol, CAROL)] {
        let link = alice.create_invite(net).await.unwrap();
        assert!(link.starts_with("rainshadow://127.0.0.1:"), "{link}");
        c.join_network(&link, nick).await.unwrap();
        alice.poll_once().await.unwrap();
        let evs = c.poll_once().await.unwrap();
        let opened = evs
            .iter()
            .position(|e| matches!(e, Event::BufferOpened(b) if b.id == BufferId::Network(net)))
            .expect("BufferOpened for the network");
        let joined = evs
            .iter()
            .position(|e| matches!(e, Event::NetworkJoined(i) if i.id == net))
            .expect("NetworkJoined");
        assert!(opened < joined, "BufferOpened must precede NetworkJoined");
    }
    poll(&[&alice, &bob, &carol]).await;
    for c in [&alice, &bob, &carol] {
        let nets = c.networks().await;
        assert_eq!(nets.len(), 1);
        assert_eq!(nets[0].name, NETWORK);
        assert_eq!(nets[0].member_count, 3);
        assert_eq!(
            nicks(c, &BufferId::Network(net)).await,
            vec![format!("@{ALICE}"), BOB.to_string(), CAROL.to_string()]
        );
    }
    // fingerprints agree across clients (safety numbers)
    assert_eq!(
        bob.whois(net, ALICE).await.unwrap().fingerprint,
        alice.networks().await[0].my_fingerprint
    );

    // --- nick change -------------------------------------------------------------------
    bob.set_nick(net, "berryrenamed").await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert!(nicks(&carol, &BufferId::Network(net)).await.contains(&"berryrenamed".into()));
    bob.set_nick(net, BOB).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;

    // --- open channel + external join ------------------------------------------------
    let open = alice.create_channel(net, OPEN_CHAN, false).await.unwrap();
    assert_eq!(open, chan(&alice, net, OPEN_CHAN).await);
    alice.set_topic(&open, TOPIC).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let listed = bob.list_channels(net).await.unwrap();
    assert!(listed.iter().any(|c| c.name == OPEN_CHAN && !c.joined), "{listed:?}");
    assert_eq!(bob.join_channel(net, OPEN_CHAN).await.unwrap(), open);
    assert_eq!(carol.join_channel(net, OPEN_CHAN).await.unwrap(), open);
    poll(&[&alice, &bob, &carol]).await;
    for c in [&alice, &bob, &carol] {
        assert_eq!(nicks(c, &open).await.len(), 3, "channel members");
    }
    let binfo = bob.buffers().await.into_iter().find(|b| b.id == open).unwrap();
    assert_eq!(binfo.topic.as_deref(), Some(TOPIC));

    // --- messages, replies, actions, edits, reactions ----------------------------------
    let root = alice.send(&open, MSG_ROOT, None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let reply = bob.send(&open, MSG_REPLY, Some(root)).await.unwrap();
    carol.send_action(&open, MSG_ACTION, None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    alice.edit(&open, root, MSG_EDIT).await.unwrap();
    assert!(bob.edit(&open, root, "hijack").await.is_err(), "edit is own-only");
    bob.react(&open, root, "🧑‍🔬", false).await.unwrap();
    carol.react(&open, root, "🧑‍🔬", false).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    for c in [&alice, &bob, &carol] {
        let h = c.history(&open, 100).await.unwrap();
        let r = h.iter().find(|l| l.id == Some(root)).expect("root in history");
        assert_eq!(r.text, MSG_EDIT);
        assert!(r.edited);
        assert_eq!(r.reply_count, 1);
        assert_eq!(r.reactions.len(), 1);
        assert_eq!(r.reactions[0].nicks.len(), 2);
        let rp = h.iter().find(|l| l.id == Some(reply)).expect("reply in history");
        assert_eq!(rp.reply_to, Some(root));
        assert!(h.iter().any(|l| l.kind == LineKind::Action && l.text == MSG_ACTION));
        let th = c.thread(&open, root).await.unwrap();
        assert_eq!(th.len(), 2);
        let prefix = &root.to_hex()[..6];
        assert_eq!(c.resolve_msgid(&open, prefix).await.unwrap(), root);
    }

    // --- closed channel invite ----------------------------------------------------------
    let secret = alice.create_channel(net, SECRET_CHAN, true).await.unwrap();
    alice.set_topic(&secret, SECRET_TOPIC).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert!(
        !carol.list_channels(net).await.unwrap().iter().any(|c| c.name == SECRET_CHAN),
        "closed channels are not in the directory"
    );
    assert!(bob.join_channel(net, SECRET_CHAN).await.is_err());
    alice.invite(&secret, BOB).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert!(bob.buffers().await.iter().any(|b| b.id == secret && b.closed));
    alice.send(&secret, MSG_SECRET, None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert!(texts(&bob.history(&secret, 100).await.unwrap()).contains(&format!("{ALICE}: {MSG_SECRET}")));
    assert!(carol.history(&secret, 100).await.is_err() || carol.history(&secret, 100).await.unwrap().is_empty());
    // carol is on the network but wasn't invited: nothing she processed names it.
    assert!(!carol.list_channels(net).await.unwrap().iter().any(|c| c.name == SECRET_CHAN));
    let ch = texts(&carol.history(&BufferId::Network(net), 500).await.unwrap()).join("\n");
    assert!(!ch.contains(&SECRET_CHAN[1..]) && !ch.contains(SECRET_TOPIC), "{ch}");

    // --- carol encrypts at rest, with history, MLS state and secrets already on disk -----
    carol.enable_encryption(PASSCODE).await.unwrap();
    assert!(carol.encryption_status().await.unwrap().is_encrypted());

    // --- query -------------------------------------------------------------------------
    let q = bob.open_query(net, CAROL).await.unwrap();
    bob.send(&q, MSG_QUERY, None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    let cq = carol
        .buffers()
        .await
        .into_iter()
        .find(|b| matches!(b.id, BufferId::Query { .. }))
        .expect("carol has the query buffer");
    assert_eq!(cq.title, BOB, "query title is the peer nick");
    assert!(texts(&carol.history(&cq.id, 100).await.unwrap()).contains(&format!("{BOB}: {MSG_QUERY}")));
    assert!(!alice.buffers().await.iter().any(|b| matches!(b.id, BufferId::Query { .. })));

    // --- part ----------------------------------------------------------------------------
    carol.part(&open, Some(PART_REASON)).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    poll(&[&alice, &bob]).await;
    assert_eq!(nicks(&alice, &open).await, vec![format!("@{ALICE}"), BOB.to_string()]);
    assert!(!carol.buffers().await.iter().any(|b| b.id == open));
    bob.send(&open, MSG_AFTER_PART, None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert!(texts(&alice.history(&open, 100).await.unwrap()).contains(&format!("{BOB}: {MSG_AFTER_PART}")));

    // --- restart from data dir ----------------------------------------------------------
    alice.shutdown().await.unwrap();
    drop(alice);
    let alice = client(dirs[0].path()).await;
    assert_eq!(alice.networks().await[0].name, NETWORK);
    let h = texts(&alice.history(&open, 100).await.unwrap());
    assert!(h.contains(&format!("{ALICE}: {MSG_EDIT}")), "{h:?}");
    alice.send(&open, MSG_RESTART, None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert!(texts(&bob.history(&open, 100).await.unwrap()).contains(&format!("{ALICE}: {MSG_RESTART}")));
    // a restarted op can still invite
    let d4 = tempfile::tempdir().unwrap();
    let dave = client(d4.path()).await;
    let link = alice.create_invite(net).await.unwrap();
    dave.join_network(&link, "davenick").await.unwrap();
    poll(&[&alice, &dave, &bob, &carol]).await;
    assert_eq!(dave.networks().await.len(), 1);
    assert_eq!(dave.networks().await[0].member_count, 4);
    let dave_info = dave.networks().await.remove(0);

    // --- network kick: rotation over HTTP, everyone keeps talking -----------------------
    assert_eq!(alice.dev_info(net).await.unwrap().generation, 0);
    alice.kick_from_network(net, "davenick", None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    dave.poll_once().await.unwrap();
    assert!(dave.networks().await.is_empty(), "dave is off the network");
    for c in [&alice, &bob, &carol] {
        let d = c.dev_info(net).await.unwrap();
        assert_eq!((d.generation, d.members.len()), (1, 3));
        assert!(d.key_registered);
        let st = c.dev_check_key(net).await.unwrap();
        assert!(st.valid && st.expires_in.is_none(), "{st:?}");
    }
    bob.send(&open, MSG_AFTER_KICK, None).await.unwrap();
    poll(&[&alice, &bob, &carol]).await;
    assert!(texts(&alice.history(&open, 100).await.unwrap()).contains(&format!("{BOB}: {MSG_AFTER_KICK}")));
    // Objects are stored under scoped IDs only (SPEC §6.1).
    let d = alice.dev_info(net).await.unwrap();
    let mut inner_ids = vec![("network mailbox", &d.network_mailbox)];
    for (what, m) in [("welcome inbox", &d.welcome_inbox), ("kp store", &d.kp_store)] {
        inner_ids.extend(m.iter().map(|m| (what, m)));
    }
    inner_ids.extend(d.groups.iter().map(|g| ("group mailbox", &g.mailbox)));

    // --- metadata scan of the real server DB ------------------------------------------
    let mut needles: Vec<(String, Vec<u8>)> = [
        NETWORK, ALICE, BOB, CAROL, "davenick", "berryrenamed", OPEN_CHAN, SECRET_CHAN,
        &OPEN_CHAN[1..], &SECRET_CHAN[1..], TOPIC, SECRET_TOPIC, MSG_ROOT, MSG_REPLY, MSG_EDIT, MSG_SECRET,
        MSG_QUERY, MSG_ACTION, MSG_AFTER_PART, MSG_RESTART, PART_REASON,
    ]
    .iter()
    .map(|s| (s.to_string(), s.as_bytes().to_vec()))
    .collect();
    for c in [&alice, &bob, &carol] {
        let ni = c.networks().await.remove(0);
        needles.push((format!("member id of {}", ni.my_nick), ni.my_member.0.to_vec()));
        needles.push((format!("fingerprint of {}", ni.my_nick), ni.my_fingerprint.0.to_vec()));
    }
    needles.push(("member id of dave".into(), dave_info.my_member.0.to_vec()));
    needles.push(("fingerprint of dave".into(), dave_info.my_fingerprint.0.to_vec()));
    for (what, m) in &inner_ids {
        let inner = rainshadow_proto::b64::decode(&m.inner).unwrap();
        needles.push((format!("inner id of a {what}"), inner));
    }
    needles.push(("network group id".into(), net.0.to_vec()));
    needles.push(("root msgid".into(), root.0.to_vec()));
    needles.push(("reply msgid".into(), reply.0.to_vec()));

    for c in [&alice, &bob, &carol, &dave] {
        c.shutdown().await.unwrap();
    }
    let hits = scan_db(&server.db_path, &needles);
    assert!(hits.is_empty(), "plaintext metadata found in server DB:\n{}", hits.join("\n"));
    // Control: the scan does see stored (scoped) IDs.
    let og = d.groups.iter().find(|g| g.buffer == open).unwrap();
    let stored = rainshadow_proto::b64::decode(&og.mailbox.stored).unwrap();
    assert!(!scan_db(&server.db_path, &[("stored id".into(), stored)]).is_empty());

    // --- encrypted data dirs (bob, carol): nothing above, nor any secret ---------------
    // alice's plaintext dir has the secrets the others hold too.
    let st: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dirs[0].path().join("state.json")).unwrap()).unwrap();
    let secrets: Vec<String> = ["network_secret", "write_key", "prev_write_key"]
        .iter()
        .map(|k| st["networks"][0][k].as_str().unwrap().to_string())
        .collect();
    for s in &secrets {
        needles.push(("secret (b64url)".into(), s.as_bytes().to_vec()));
        needles.push(("secret".into(), rainshadow_proto::b64::decode(s).unwrap()));
    }
    // The scan would see them: alice's dir is plaintext.
    let alice_hits = scan_dir(dirs[0].path(), &needles, false);
    for want in [NETWORK, &SECRET_CHAN[1..], "secret (b64url)"] {
        assert!(alice_hits.iter().any(|h| h.contains(want)), "{want}: {alice_hits:?}");
    }
    for d in &dirs[1..] {
        let hits = scan_dir(d.path(), &needles, true);
        assert!(hits.is_empty(), "plaintext in encrypted data dir:\n{}", hits.join("\n"));
    }
    // And they open again with the passcode, everything still there.
    drop((bob, carol));
    let bob = client(dirs[1].path()).await;
    assert!(texts(&bob.history(&secret, 100).await.unwrap()).contains(&format!("{ALICE}: {MSG_SECRET}")));
    let carol = client(dirs[2].path()).await;
    let cq = carol.buffers().await.into_iter().find(|b| matches!(b.id, BufferId::Query { .. })).unwrap();
    assert!(texts(&carol.history(&cq.id, 100).await.unwrap()).contains(&format!("{BOB}: {MSG_QUERY}")));
    server.task.abort();
}

/// Scan every file under a data dir, and its relative path, for the needles. With
/// `encrypted`, every file but `lock` and `vault.json` must also be ciphertext.
fn scan_dir(dir: &Path, needles: &[(String, Vec<u8>)], encrypted: bool) -> Vec<String> {
    let expanded: Vec<(String, &'static str, Vec<u8>)> = needles
        .iter()
        .flat_map(|(label, n)| encodings(n).into_iter().map(move |(e, b)| (label.clone(), e, b)))
        .collect();
    let mut hits = vec![];
    let mut stack = vec![dir.to_path_buf()];
    let mut nfiles = 0;
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            nfiles += 1;
            let rel = p.strip_prefix(dir).unwrap().display().to_string();
            let bytes = std::fs::read(&p).unwrap();
            for (label, enc, n) in &expanded {
                if contains(&bytes, n) {
                    hits.push(format!("{rel}: {label} ({enc})"));
                }
                if contains(rel.as_bytes(), n) {
                    hits.push(format!("file name {rel}: {label} ({enc})"));
                }
            }
            if encrypted && rel != "lock" && rel != atrest::VAULT_FILE && !atrest::is_encrypted(&bytes) {
                hits.push(format!("{rel}: not encrypted"));
            }
        }
    }
    assert!(nfiles >= 4, "expected a populated data dir: {}", dir.display());
    hits.sort();
    hits.dedup();
    hits
}

// ---------------------------------------------------------------------------------------
// DB scanning
// ---------------------------------------------------------------------------------------

/// Every byte string a needle could plausibly appear as.
fn encodings(needle: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    let mut out: Vec<(&'static str, Vec<u8>)> = vec![("raw", needle.to_vec())];
    if let Ok(s) = std::str::from_utf8(needle) {
        out.push(("utf16le", s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()));
        out.push(("utf16be", s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect()));
        out.push(("lowercase", s.to_lowercase().into_bytes()));
    }
    let hex: String = needle.iter().map(|b| format!("{b:02x}")).collect();
    out.push(("hex", hex.into_bytes()));
    // base64 at each alignment: encode (pad ++ needle) and keep only the characters that
    // depend solely on needle bytes.
    for (name, eng) in [
        ("b64", &base64::engine::general_purpose::STANDARD_NO_PAD),
        ("b64url", &base64::engine::general_purpose::URL_SAFE_NO_PAD),
    ] {
        for pad in 0..3usize {
            let mut buf = vec![0u8; pad];
            buf.extend_from_slice(needle);
            let enc = eng.encode(&buf);
            let skip = match pad {
                0 => 0,
                1 => 2,
                _ => 3,
            };
            // Drop the last (possibly partial) group too.
            let end = enc.len().saturating_sub(4);
            if end > skip + 6 {
                out.push((name, enc.as_bytes()[skip..end].to_vec()));
            }
        }
    }
    out
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

fn scan_db(path: &Path, needles: &[(String, Vec<u8>)]) -> Vec<String> {
    let conn = rusqlite::Connection::open(path).unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(!tables.is_empty());
    let expanded: Vec<(String, &'static str, Vec<u8>)> = needles
        .iter()
        .flat_map(|(label, n)| encodings(n).into_iter().map(move |(e, b)| (label.clone(), e, b)))
        .collect();

    let mut hits = Vec::new();
    let mut cells = 0usize;
    for t in &tables {
        let mut stmt = conn.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let ncols = stmt.column_count();
        let cols: Vec<String> = (0..ncols).map(|i| stmt.column_name(i).unwrap().to_string()).collect();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for (i, col) in cols.iter().enumerate() {
                cells += 1;
                let bytes: Vec<u8> = match row.get_ref(i).unwrap() {
                    rusqlite::types::ValueRef::Null => continue,
                    rusqlite::types::ValueRef::Integer(v) => v.to_string().into_bytes(),
                    rusqlite::types::ValueRef::Real(v) => v.to_string().into_bytes(),
                    rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => b.to_vec(),
                };
                for (label, enc, n) in &expanded {
                    if contains(&bytes, n) {
                        hits.push(format!("{t}.{col}: {label} ({enc})"));
                    }
                }
            }
        }
    }
    assert!(cells > 50, "expected a populated DB, scanned only {cells} cells");
    // Also scan the raw files (DB + WAL) in case of free pages holding old data.
    for suffix in ["", "-wal"] {
        let p = PathBuf::from(format!("{}{suffix}", path.display()));
        if let Ok(raw) = std::fs::read(&p) {
            for (label, enc, n) in &expanded {
                if contains(&raw, n) {
                    hits.push(format!("file {}: {label} ({enc})", p.display()));
                }
            }
        }
    }
    hits.sort();
    hits.dedup();
    hits
}

/// Shared files (SPEC §8.8) over real HTTP: a three-chunk file (full chunks are the largest
/// envelope the server takes) reaches bob intact, and the server DB holds no name, caption
/// or content.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_over_http_leak_nothing() {
    use rainshadow_core::files::CHUNK_LEN;
    const NAME: &str = "kelp-ledger.pdf";
    const CAPTION: &str = "the ledger of every salmon counted";
    let server = start_server().await;
    let dirs: Vec<tempfile::TempDir> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = client(dirs[0].path()).await;
    let bob = client(dirs[1].path()).await;
    let net = alice.create_network(&server.create_link, NETWORK, ALICE).await.unwrap();
    let link = alice.create_invite(net).await.unwrap();
    bob.join_network(&link, BOB).await.unwrap();
    alice.poll_once().await.unwrap();
    bob.poll_once().await.unwrap();
    poll(&[&alice, &bob]).await;
    alice.create_channel(net, OPEN_CHAN, false).await.unwrap();
    poll(&[&alice, &bob]).await;
    bob.join_channel(net, OPEN_CHAN).await.unwrap();
    poll(&[&alice, &bob]).await;
    let ch = chan(&alice, net, OPEN_CHAN).await;

    // Distinctive, non-repeating content.
    let data: Vec<u8> = (0..2 * CHUNK_LEN + 4321)
        .map(|i| (i as u32).wrapping_mul(2_654_435_761).to_be_bytes()[i % 4])
        .collect();
    let id = alice.send_file_bytes(&ch, NAME, data.clone(), CAPTION, None).await.unwrap();
    poll(&[&alice, &bob]).await;
    let bch = chan(&bob, net, OPEN_CHAN).await;
    let line = bob.history(&bch, 50).await.unwrap().into_iter().find(|l| l.id == Some(id)).unwrap();
    assert_eq!(line.text, CAPTION);
    assert_eq!(line.file.as_ref().unwrap().name, NAME);
    assert_eq!(bob.fetch_file(&bch, id).await.unwrap(), data);

    for c in [&alice, &bob] {
        c.shutdown().await.unwrap();
    }
    let mut needles: Vec<(String, Vec<u8>)> =
        [NAME, "kelp-ledger", CAPTION].iter().map(|s| (s.to_string(), s.as_bytes().to_vec())).collect();
    for at in [0, 1000, CHUNK_LEN - 16, CHUNK_LEN + 7, 2 * CHUNK_LEN + 100] {
        needles.push((format!("file bytes at {at}"), data[at..at + 24].to_vec()));
    }
    let hits = scan_db(&server.db_path, &needles);
    assert!(hits.is_empty(), "file plaintext found in server DB:\n{}", hits.join("\n"));
    server.task.abort();
}

/// The scanner must actually find planted plaintext in the encodings it claims to cover.
#[test]
fn scanner_detects_planted_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plant.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE t (a BLOB, b TEXT)").unwrap();
    let secret = "the orca knows the way";
    let mut rows: Vec<Vec<u8>> = encodings(secret.as_bytes()).into_iter().map(|(_, e)| e).collect();
    // full base64 of the secret behind 0, 1 and 2 bytes of junk
    for pad in 0..3usize {
        let mut v = vec![7u8; pad];
        v.extend_from_slice(secret.as_bytes());
        rows.push(base64::engine::general_purpose::STANDARD.encode(&v).into_bytes());
    }
    for _ in 0..60 {
        conn.execute("INSERT INTO t VALUES (?1, 'filler')", [b"x".to_vec()]).unwrap();
    }
    for (i, r) in rows.iter().enumerate() {
        conn.execute("INSERT INTO t VALUES (?1, ?2)", rusqlite::params![r, format!("row{i}")])
            .unwrap();
    }
    drop(conn);
    let hits = scan_db(&path, &[("secret".into(), secret.as_bytes().to_vec())]);
    for enc in ["(raw)", "(b64)", "(b64url)", "(utf16le)", "(utf16be)", "(hex)"] {
        assert!(hits.iter().any(|h| h.starts_with("t.a") && h.ends_with(enc)), "{enc}: {hits:?}");
    }
    assert!(scan_db(&path, &[("absent".into(), b"not planted anywhere".to_vec())]).is_empty());
}
