//! rainshadow-push binary: see SPEC.md §8.9 and the library docs.
//!
//! Settings come from flags, then environment variables, then `--config <file.toml>`
//! (same names, snake_case: `listen`, `keys`, `apns_key`, `apns_key_id`, `apns_team_id`,
//! `apns_topic`), then defaults.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::{Args as ClapArgs, Parser, Subcommand};
use rainshadow_proto::b64;
use rainshadow_push::{
    ApnsConfig, ApnsPusher, KeyFile, Limits, NoopPusher, Pusher, Relay, RelayKeys, router,
    spawn_sweeper,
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
    /// Devices tracked in the rate table at once; bounds the relay's memory [default: 16384].
    #[arg(long, env = "RAINSHADOW_PUSH_MAX_TOKENS")]
    max_tokens: Option<usize>,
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
    /// Manage the relay's HPKE keys.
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
    /// Print key IDs and public keys (base64url): what the app pins.
    List,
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
    for k in RelayKeys::load(path)?.public() {
        println!("{}\t{}", k.key_id, b64::encode(&k.public_key.0));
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
    let keys = RelayKeys::load(&keys_path)?;
    let pusher: Arc<dyn Pusher> = match s.apns_key.or(f.apns_key) {
        Some(p8) => {
            let need = |v: Option<String>, name: &str| {
                v.with_context(|| format!("--apns-key needs --{name} too"))
            };
            let cfg = ApnsConfig {
                key_id: need(s.apns_key_id.or(f.apns_key_id), "apns-key-id")?,
                team_id: need(s.apns_team_id.or(f.apns_team_id), "apns-team-id")?,
                topic: need(s.apns_topic.or(f.apns_topic), "apns-topic")?,
            };
            Arc::new(ApnsPusher::new(cfg, &p8)?)
        }
        None => {
            tracing::warn!("no --apns-key: pushes are logged, not sent");
            Arc::new(NoopPusher)
        }
    };

    let mut limits = Limits::default();
    if let Some(n) = s.max_tokens.or(f.max_tokens) {
        limits.max_tokens = n.max(1);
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
    let served = server.serve(router(relay).into_make_service()).await;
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
