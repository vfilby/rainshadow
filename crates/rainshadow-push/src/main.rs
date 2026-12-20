//! rainshadow-push binary: see SPEC.md §8.9 and the library docs.
//!
//! Settings come from flags, then environment variables, then `--config <file.toml>`
//! (same names, snake_case: `listen`, `keys`, `apns_key`, `apns_key_id`, `apns_team_id`,
//! `apns_topic`, `fcm_service_account`, `webpush_contact`, `webpush_hosts`, `max_tokens`,
//! `batch_window`, `sender_burst`, `device_burst`, `source_rate`, `source_burst`,
//! `bad_token_burst`, `trust_proxy`), then defaults.
//!
//! Which devices the relay can reach depends on what it is given: APNs needs the `.p8`
//! key, FCM a Firebase service account. Web Push (UnifiedPush on Android) needs the VAPID
//! key in the key file, which `serve` makes on its first start (`key vapid` prints it).
//! Kinds without a key are logged, not sent.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::{Args as ClapArgs, Parser, Subcommand};
use rainshadow_proto::b64;
use rainshadow_push::{
    ApnsConfig, ApnsPusher, FcmPusher, KeyFile, Limits, MultiPusher, NoopPusher, Pusher, Relay,
    RelayKeys, WebPushConfig, WebPushPusher, router, spawn_sweeper, webpush,
};
use serde::Deserialize;

const DEFAULT_LISTEN: &str = "127.0.0.1:7979";
const DEFAULT_KEYS: &str = "relay-keys.json";

#[derive(Parser, Debug)]
#[command(name = "rainshadow-push", version = rainshadow_version::LONG, about = "rainshadow push relay")]
struct Cli {
    /// TOML file with any of the settings below.
    #[arg(long, env = "RAINSHADOW_PUSH_CONFIG", global = true)]
    config: Option<PathBuf>,
    /// Relay key file (JSON; created by `key new`).
    #[arg(long, env = "RAINSHADOW_PUSH_KEYS", global = true)]
    keys: Option<PathBuf>,
    #[command(flatten)]
    serve: ServeArgs,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(ClapArgs, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServeArgs {
    /// Address to listen on [default: 127.0.0.1:7979].
    #[arg(long, env = "RAINSHADOW_PUSH_LISTEN")]
    listen: Option<SocketAddr>,
    /// APNs auth key (.p8). Without it pushes are logged, not sent.
    #[arg(long, env = "RAINSHADOW_PUSH_APNS_KEY")]
    apns_key: Option<PathBuf>,
    /// APNs key ID (10 characters, from the Apple developer portal).
    #[arg(long, env = "RAINSHADOW_PUSH_APNS_KEY_ID")]
    apns_key_id: Option<String>,
    /// Apple developer team ID.
    #[arg(long, env = "RAINSHADOW_PUSH_APNS_TEAM_ID")]
    apns_team_id: Option<String>,
    /// The iOS app's bundle ID.
    #[arg(long, env = "RAINSHADOW_PUSH_APNS_TOPIC")]
    apns_topic: Option<String>,
    /// Firebase service account key (JSON) for FCM (Android with Google Play services).
    /// Without it FCM pushes are logged, not sent.
    #[arg(long, env = "RAINSHADOW_PUSH_FCM_SERVICE_ACCOUNT")]
    fcm_service_account: Option<PathBuf>,
    /// VAPID contact (`mailto:…` or `https://…`) put in Web Push requests so a push
    /// server's operator can reach this relay's. Optional.
    #[arg(long, env = "RAINSHADOW_PUSH_WEBPUSH_CONTACT")]
    webpush_contact: Option<String>,
    /// Web Push endpoint hosts the relay posts to, comma-separated (a host or a parent
    /// domain: `ntfy.sh` allows `up.ntfy.sh`). Unset: any public host. Private, loopback
    /// and link-local addresses are always refused.
    #[arg(long, env = "RAINSHADOW_PUSH_WEBPUSH_HOSTS", value_delimiter = ',')]
    webpush_hosts: Option<Vec<String>>,
    /// Devices tracked in the rate table at once; bounds the relay's memory [default: 16384].
    #[arg(long, env = "RAINSHADOW_PUSH_MAX_TOKENS")]
    max_tokens: Option<usize>,
    /// Seconds over which pushes are batched: a push waits a random 0 to this for a batch
    /// (at most twice this), and pushes in a batch leave together in random order, so devices
    /// woken together are harder to link by timing. 0 sends each push at once [default: 3].
    #[arg(long, env = "RAINSHADOW_PUSH_BATCH_WINDOW")]
    batch_window: Option<f64>,
    /// Wake-ups one member may send one device in one conversation at once; the allowance
    /// refills over a minute. Past it, that member's wake-ups there pause for a minute, and
    /// the device is told once. 0 turns the limit off [default: 20].
    #[arg(long, env = "RAINSHADOW_PUSH_SENDER_BURST")]
    sender_burst: Option<u32>,
    /// Preview pushes one device may get at once across all conversations and members;
    /// refills over a minute, then a minute's pause with one notice. 0 turns the limit off
    /// [default: 60].
    #[arg(long, env = "RAINSHADOW_PUSH_DEVICE_BURST")]
    device_burst: Option<u32>,
    /// POST requests per second one client IP may sustain; 0 turns the limit off
    /// [default: 10].
    #[arg(long, env = "RAINSHADOW_PUSH_SOURCE_RATE")]
    source_rate: Option<f64>,
    /// POST requests one client IP may send at once before the rate applies [default: 100].
    #[arg(long, env = "RAINSHADOW_PUSH_SOURCE_BURST")]
    source_burst: Option<u32>,
    /// This many BadDeviceToken answers from Apple within a minute hold all pushes for 30 s;
    /// 0 turns the hold off [default: 32].
    #[arg(long, env = "RAINSHADOW_PUSH_BAD_TOKEN_BURST")]
    bad_token_burst: Option<usize>,
    /// Take the client IP from the last X-Forwarded-For entry. Only behind a reverse proxy
    /// that sets it.
    #[arg(long, env = "RAINSHADOW_PUSH_TRUST_PROXY", default_missing_value = "true", num_args = 0..=1)]
    trust_proxy: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    keys: Option<PathBuf>,
    #[serde(flatten)]
    serve: ServeArgs,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run the relay (the default).
    Serve,
    /// Manage the relay's keys: the HPKE keys caps are sealed to, and the VAPID key.
    #[command(subcommand)]
    Key(KeyCmd),
    /// Check that the relay at --listen answers, for container health checks. Exits 0 if
    /// `/healthz` says ok.
    Health,
}

#[derive(Subcommand, Debug)]
enum KeyCmd {
    /// Add a key (creating the file if needed). Clients seal to the newest key.
    New,
    /// Print key IDs and public keys (base64url): what the app pins. The last line is the
    /// VAPID public key, if there is one.
    List,
    /// Print the VAPID public key (RFC 8292): what the Android app registers with its
    /// UnifiedPush distributor. `serve` makes the key on its first start; this adds it to a
    /// file that has none. Never rotate it casually: existing registrations are bound to it.
    Vapid,
    /// Remove a key. Only once every cap sealed to it has expired (30 days after the next
    /// key was added).
    Retire { key_id: u8 },
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Connects to the listen address (an unspecified address means this host) and checks that
/// `/healthz` answers 200.
fn health(mut addr: SocketAddr) -> anyhow::Result<()> {
    use std::io::{Read, Write};
    if addr.ip().is_unspecified() {
        addr.set_ip(match addr {
            SocketAddr::V4(_) => [127, 0, 0, 1].into(),
            SocketAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
        });
    }
    let t = Duration::from_secs(3);
    let mut s = std::net::TcpStream::connect_timeout(&addr, t)
        .with_context(|| format!("connecting to {addr}"))?;
    s.set_read_timeout(Some(t))?;
    s.set_write_timeout(Some(t))?;
    s.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut head = [0u8; 12];
    s.read_exact(&mut head)?;
    anyhow::ensure!(
        head.starts_with(b"HTTP/1.") && &head[9..12] == b"200",
        "unexpected answer: {}",
        String::from_utf8_lossy(&head)
    );
    Ok(())
}

fn list_keys(path: &Path) -> anyhow::Result<()> {
    let keys = RelayKeys::load(path)?;
    for k in keys.public() {
        println!("{}\t{}", k.key_id, b64::encode(&k.public_key.0));
    }
    if let Some(seed) = keys.vapid_seed() {
        println!("vapid\t{}", webpush::vapid_public(&webpush::vapid_key(seed)?));
    }
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    let file = match &cli.config {
        Some(p) => toml::from_str::<ConfigFile>(
            &std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?,
        )
        .with_context(|| format!("parsing {}", p.display()))?,
        None => ConfigFile::default(),
    };
    let keys_path = cli
        .keys
        .or(file.keys)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_KEYS));

    match cli.cmd {
        Some(Cmd::Key(KeyCmd::New)) => {
            let mut f = KeyFile::read_or_default(&keys_path)?;
            let id = f.add(now_ms())?;
            f.write(&keys_path)?;
            eprintln!("added key {id} to {}", keys_path.display());
            return list_keys(&keys_path);
        }
        Some(Cmd::Key(KeyCmd::List)) => return list_keys(&keys_path),
        Some(Cmd::Key(KeyCmd::Vapid)) => {
            let mut f = KeyFile::read(&keys_path)?;
            if f.ensure_vapid() {
                f.write(&keys_path)?;
                eprintln!("added the VAPID key to {}", keys_path.display());
            }
            let keys = RelayKeys::load(&keys_path)?;
            let seed = keys.vapid_seed().context("no VAPID key")?;
            println!("{}", webpush::vapid_public(&webpush::vapid_key(seed)?));
            return Ok(());
        }
        Some(Cmd::Key(KeyCmd::Retire { key_id })) => {
            let mut f = KeyFile::read(&keys_path)?;
            f.retire(key_id)?;
            f.write(&keys_path)?;
            eprintln!("retired key {key_id}");
            return Ok(());
        }
        Some(Cmd::Serve) | Some(Cmd::Health) | None => {}
    }

    let s = cli.serve;
    let f = file.serve;
    let listen = s
        .listen
        .or(f.listen)
        .unwrap_or_else(|| DEFAULT_LISTEN.parse().expect("default listen"));
    if matches!(cli.cmd, Some(Cmd::Health)) {
        return health(listen);
    }
    // The VAPID key is made here rather than by a separate step: a relay that serves at all
    // should reach Android phones, and the key lives next to the HPKE keys in the same file.
    {
        let mut f = KeyFile::read(&keys_path)?;
        if f.ensure_vapid() {
            f.write(&keys_path)?;
            tracing::info!(keys = %keys_path.display(), "made the relay's VAPID key (Web Push); `key list` prints it");
        }
    }
    let keys = RelayKeys::load(&keys_path)?;
    let mut multi = MultiPusher::default();
    match s.apns_key.or(f.apns_key) {
        Some(p8) => {
            let need = |v: Option<String>, name: &str| {
                v.with_context(|| format!("--apns-key needs --{name} too"))
            };
            let cfg = ApnsConfig {
                key_id: need(s.apns_key_id.or(f.apns_key_id), "apns-key-id")?,
                team_id: need(s.apns_team_id.or(f.apns_team_id), "apns-team-id")?,
                topic: need(s.apns_topic.or(f.apns_topic), "apns-topic")?,
            };
            multi.apns = Some(Arc::new(ApnsPusher::new(cfg, &p8)?));
        }
        None => tracing::warn!("no --apns-key: APNs pushes are logged, not sent"),
    }
    match s.fcm_service_account.or(f.fcm_service_account) {
        Some(path) => multi.fcm = Some(Arc::new(FcmPusher::new(&path)?)),
        None => tracing::warn!("no --fcm-service-account: FCM pushes are logged, not sent"),
    }
    match keys.vapid_seed() {
        Some(seed) => {
            // Empty values (an unset compose variable) mean "not set", not "nothing allowed".
            let cfg = WebPushConfig {
                contact: s.webpush_contact.or(f.webpush_contact).map(|c| c.trim().to_owned()).filter(|c| !c.is_empty()),
                hosts: s
                    .webpush_hosts
                    .or(f.webpush_hosts)
                    .map(|h| h.into_iter().map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect::<Vec<_>>())
                    .filter(|h| !h.is_empty()),
            };
            let p = WebPushPusher::new(cfg, webpush::vapid_key(seed)?)?;
            tracing::info!(vapid = p.public_key(), "Web Push on");
            multi.webpush = Some(Arc::new(p));
        }
        None => tracing::warn!("no VAPID key in the key file: Web Push pushes are logged, not sent"),
    }
    let pusher: Arc<dyn Pusher> = if multi.is_empty() { Arc::new(NoopPusher) } else { Arc::new(multi) };

    let mut limits = Limits::default();
    if let Some(n) = s.max_tokens.or(f.max_tokens) {
        limits.max_tokens = n.max(1);
    }
    if let Some(w) = s.batch_window.or(f.batch_window) {
        anyhow::ensure!(
            (0.0..=60.0).contains(&w),
            "--batch-window must be 0 to 60 seconds"
        );
        limits.batch_window = Duration::from_secs_f64(w);
    }
    if let Some(n) = s.sender_burst.or(f.sender_burst) {
        limits.sender_burst = n;
    }
    if let Some(n) = s.device_burst.or(f.device_burst) {
        limits.device_burst = n;
    }
    if let Some(r) = s.source_rate.or(f.source_rate) {
        limits.source_rate = r.max(0.0);
    }
    if let Some(b) = s.source_burst.or(f.source_burst) {
        limits.source_burst = b;
    }
    if let Some(n) = s.bad_token_burst.or(f.bad_token_burst) {
        limits.bad_token_burst = n;
    }
    if let Some(t) = s.trust_proxy.or(f.trust_proxy) {
        limits.trust_proxy = t;
    }
    let relay = Relay::new(keys, pusher, limits);
    let sweeper = spawn_sweeper(relay.clone(), Duration::from_secs(60));
    tracing::info!(%listen, keys = %keys_path.display(), "rainshadow-push listening");
    let handle = axum_server::Handle::new();
    tokio::spawn({
        let handle = handle.clone();
        async move {
            shutdown_signal().await;
            handle.graceful_shutdown(Some(Duration::from_secs(10)));
        }
    });
    let mut server = axum_server::bind(listen).handle(handle);
    // A client gets this long to send its request head (slow loris).
    server
        .http_builder()
        .http1()
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(Duration::from_secs(10));
    // With connect info: the per-source limits key on the peer's address.
    let served = server
        .serve(router(relay).into_make_service_with_connect_info::<SocketAddr>())
        .await;
    sweeper.abort();
    served.with_context(|| format!("serving on {listen}"))
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
}
