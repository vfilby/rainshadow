//! `rainshadow-bot`: run a bot as an always-on rainshadow member (SPEC §8.13).
//!
//! `join` makes the bot's identity and joins a network on an invite link. `run` keeps it
//! online and serves the bot API that a bot program uses to read and post. The gateway
//! decrypts everything in every channel the bot is in: run it where you'd keep the
//! messages themselves, not on the server that relays them.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use clap::{Parser, Subcommand};
use rainshadow_bot::{Forward, Gateway, Scope};
use rainshadow_core::atrest::{self, FileAnchor};
use rainshadow_core::{Client, ClientConfig, ClientError, Event};
use zeroize::Zeroizing;

#[derive(Parser, Debug)]
#[command(name = "rainshadow-bot", version = rainshadow_version::LONG, about = "run a bot as an always-on rainshadow member")]
struct Args {
    /// The bot's own state: its identity, keys and the history of every channel it is in.
    #[arg(long, env = "RAINSHADOW_BOT_DATA_DIR", global = true)]
    data_dir: Option<PathBuf>,
    /// Encrypt the data dir with the passcode in this file (one line). A new dir needs this
    /// or --no-encrypt.
    #[arg(long, env = "RAINSHADOW_BOT_PASSCODE_FILE", global = true, conflicts_with = "passcode_cmd")]
    passcode_file: Option<PathBuf>,
    /// Like --passcode-file, but run this shell command and use what it prints.
    #[arg(long, global = true)]
    passcode_cmd: Option<String>,
    /// Keep a new data dir in plaintext files. Anyone who can read them can read the bot's
    /// history.
    #[arg(long, global = true, conflicts_with_all = ["passcode_file", "passcode_cmd"])]
    no_encrypt: bool,
    /// Remember outside the data dir that it is encrypted and how far its rollback counter
    /// got, in this directory (SPEC §9.1). Use a directory that survives restarts.
    #[arg(long, env = "RAINSHADOW_BOT_ANCHOR_DIR", global = true)]
    anchor_dir: Option<PathBuf>,
    /// What the bot does, shown to members with its bot mark (at most 200 bytes).
    #[arg(long, env = "RAINSHADOW_BOT_ABOUT", global = true, default_value = "")]
    about: String,
    /// Mailbox poll interval in milliseconds.
    #[arg(long, global = true, default_value_t = 2000)]
    poll_ms: u64,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Join a network on an invite link (from `/network invite`) and wait to be let in.
    Join {
        /// The invite link.
        link: String,
        /// The bot's nick on that network.
        #[arg(long)]
        nick: String,
        /// Give up after this many seconds. The op who made the link must be online to let
        /// the bot in.
        #[arg(long, default_value_t = 600)]
        timeout: u64,
    },
    /// Stay online and serve the bot API.
    Run {
        /// Address for the bot API. Keep it on loopback or a private network: the token is
        /// all that guards it.
        #[arg(long, env = "RAINSHADOW_BOT_LISTEN", default_value = "127.0.0.1:7880")]
        listen: SocketAddr,
        /// The API's bearer token (at least 32 characters).
        #[arg(long, env = "RAINSHADOW_BOT_TOKEN", hide_env_values = true, conflicts_with = "token_file")]
        token: Option<String>,
        /// Read the bearer token from this file.
        #[arg(long, env = "RAINSHADOW_BOT_TOKEN_FILE")]
        token_file: Option<PathBuf>,
        /// Only hand out and accept these channels (`#name`, or `#name~tag` for one secret
        /// channel). Repeatable. Default: every channel the bot is in.
        #[arg(long = "channel", value_name = "NAME")]
        channels: Vec<String>,
        /// Leave direct messages out of the API.
        #[arg(long)]
        no_queries: bool,
        /// Never send anything: the API only reads.
        #[arg(long)]
        read_only: bool,
        /// Don't share or fetch files through the API (or in forward-mode answers).
        #[arg(long, env = "RAINSHADOW_BOT_NO_FILES", value_parser = clap::builder::FalseyValueParser::new())]
        no_files: bool,
        /// Join these listed channels on start, if the bot isn't in them. Repeatable.
        #[arg(long = "join", value_name = "NAME")]
        join: Vec<String>,
        /// POST every event to this URL, and post the reply it answers with.
        #[arg(long, env = "RAINSHADOW_BOT_FORWARD_URL")]
        forward: Option<String>,
        /// Sign forwarded events with this secret (needed with --forward).
        #[arg(long, env = "RAINSHADOW_BOT_FORWARD_SECRET", hide_env_values = true)]
        forward_secret: Option<String>,
        /// With --forward: show the bot "thinking…" in the buffer while the URL works on a
        /// message, until it answers.
        #[arg(long, env = "RAINSHADOW_BOT_FORWARD_STATUS", value_parser = clap::builder::FalseyValueParser::new())]
        forward_status: bool,
        /// The bot's picture, shown beside its nick (PNG, JPEG, GIF or WebP; shrunk to a
        /// small square). Said on each network when it changes, not on every start.
        #[arg(long, env = "RAINSHADOW_BOT_AVATAR", value_name = "FILE")]
        avatar: Option<PathBuf>,
    },
    /// Check that the bot API at --listen answers, for container health checks. Exits 0 if
    /// `/healthz` says ok. Doesn't open the data dir.
    Health {
        #[arg(long, env = "RAINSHADOW_BOT_LISTEN", default_value = "127.0.0.1:7880")]
        listen: SocketAddr,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    if let Cmd::Health { listen } = args.cmd {
        return health(listen);
    }
    let client = Arc::new(open(&args).await?);
    let r = match &args.cmd {
        Cmd::Join { link, nick, timeout } => join(&client, link, nick, *timeout).await,
        Cmd::Run { .. } => run(&args, client.clone()).await,
        Cmd::Health { .. } => unreachable!(),
    };
    client.shutdown().await.ok();
    r
}

fn data_dir(args: &Args) -> PathBuf {
    args.data_dir
        .clone()
        .unwrap_or_else(|| ClientConfig::default_data_dir().with_file_name("rainshadow-bot"))
}

/// Open the bot's data dir, unlocking or creating it encrypted as the flags say.
async fn open(args: &Args) -> anyhow::Result<Client> {
    let dir = data_dir(args);
    let passcode = match (&args.passcode_file, &args.passcode_cmd) {
        (Some(f), _) => Some(passcode_from_file(f)?),
        (_, Some(c)) => Some(passcode_from_cmd(c)?),
        _ => None,
    };
    let status = atrest::inspect(&dir).with_context(|| format!("can't open {}", dir.display()))?;
    let data_key = if status.is_encrypted() {
        let p = passcode.context("the data dir is encrypted: give its passcode with --passcode-file or --passcode-cmd")?;
        Some(match atrest::unlock(&dir, &p) {
            Err(ClientError::WrongPasscode) => bail!("wrong passcode for {}", dir.display()),
            r => r?,
        })
    } else if atrest::is_new(&dir)? {
        match passcode {
            Some(p) => {
                atrest::check_new_passcode(&p)?;
                Some(atrest::create_encrypted(&dir, &p, atrest::KdfParams::DEFAULT)?)
            }
            None if args.no_encrypt => None,
            None => bail!(
                "{} is new: give a passcode to encrypt it (--passcode-file, --passcode-cmd) or keep it in plaintext with --no-encrypt",
                dir.display()
            ),
        }
    } else {
        None
    };
    let mut cfg = ClientConfig::new(dir.clone());
    cfg.poll_interval = Duration::from_millis(args.poll_ms);
    cfg.data_key = data_key;
    cfg.at_rest_anchor = args.anchor_dir.as_ref().map(|d| Arc::new(FileAnchor::new(d)) as _);
    cfg.bot = Some(args.about.clone());
    match Client::open(cfg).await {
        Ok(c) => Ok(c),
        Err(ClientError::Locked(msg)) => bail!("{msg}"),
        Err(e) => Err(e).with_context(|| format!("can't open {}", dir.display())),
    }
}

fn passcode_from_file(path: &Path) -> anyhow::Result<Zeroizing<String>> {
    let s = Zeroizing::new(std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?);
    let p = Zeroizing::new(s.trim_end_matches(['\n', '\r']).to_string());
    if p.is_empty() {
        bail!("{} is empty", path.display());
    }
    Ok(p)
}

fn passcode_from_cmd(cmd: &str) -> anyhow::Result<Zeroizing<String>> {
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("running passcode command {cmd:?}"))?;
    let bytes = Zeroizing::new(out.stdout);
    if !out.status.success() {
        bail!("passcode command {cmd:?} failed ({})", out.status);
    }
    let s = Zeroizing::new(String::from_utf8(bytes.to_vec()).context("passcode command printed non-UTF-8")?);
    let p = Zeroizing::new(s.trim_end_matches(['\n', '\r']).to_string());
    if p.is_empty() {
        bail!("passcode command {cmd:?} printed nothing");
    }
    Ok(p)
}

async fn join(client: &Client, link: &str, nick: &str, timeout: u64) -> anyhow::Result<()> {
    let mut rx = client.subscribe();
    client.join_network(link, nick).await?;
    eprintln!("asked to join as {nick}; waiting for the op who made the link to let the bot in");
    client.start();
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(Event::NetworkJoined(n)) => return Ok(n),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => return Err(anyhow::anyhow!("client stopped: {e}")),
            }
        }
    };
    let n = tokio::time::timeout(Duration::from_secs(timeout), wait)
        .await
        .context("not let in yet; run join again later, or ask the op to be online")??;
    // Let the bootstrap (nick, bot mark) go out before stopping.
    for _ in 0..3 {
        client.poll_once().await.ok();
    }
    eprintln!("joined {} as {nick}", n.name);
    eprintln!("next: start it with `rainshadow-bot run`, and add it to channels with /invite {nick}");
    Ok(())
}

async fn run(args: &Args, client: Arc<Client>) -> anyhow::Result<()> {
    let Cmd::Run {
        listen,
        token,
        token_file,
        channels,
        no_queries,
        read_only,
        no_files,
        join,
        forward,
        forward_secret,
        forward_status,
        avatar,
    } = &args.cmd
    else {
        unreachable!()
    };
    let token = match (token, token_file) {
        (Some(t), _) => t.clone(),
        (_, Some(f)) => std::fs::read_to_string(f)
            .with_context(|| format!("reading {}", f.display()))?
            .trim_end_matches(['\n', '\r'])
            .to_string(),
        _ => bail!("the bot API needs a token: --token-file or RAINSHADOW_BOT_TOKEN (make one with `openssl rand -hex 32`)"),
    };
    if token.len() < 32 {
        bail!("the token is too short: use at least 32 characters (`openssl rand -hex 32`)");
    }
    if client.networks().await.is_empty() {
        bail!("the bot isn't on a network yet: run `rainshadow-bot join <invite link> --nick <nick>` first");
    }
    let scope = Scope {
        channels: (!channels.is_empty()).then(|| channels.clone()),
        no_queries: *no_queries,
        read_only: *read_only,
        no_files: *no_files,
    };
    // Compose passes unset variables as empty strings: empty means none given.
    if let Some(path) = avatar.as_ref().filter(|p| !p.as_os_str().is_empty()) {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        client.set_avatar(Some(bytes)).await.with_context(|| format!("setting the avatar from {}", path.display()))?;
    }
    let gw = Gateway::new(client.clone(), scope).await;
    gw.spawn_pump();
    client.start();

    for name in join {
        for n in client.networks().await {
            if client.resolve_channel(n.id, name).await.is_ok() {
                continue;
            }
            match client.join_channel(n.id, name).await {
                Ok(_) => tracing::info!("joined {name} on {}", n.name),
                Err(e) => tracing::warn!("couldn't join {name} on {}: {e}", n.name),
            }
        }
    }

    // Compose passes unset variables as empty strings: empty means off.
    if let Some(url) = forward.as_ref().filter(|u| !u.is_empty()) {
        let secret = forward_secret
            .as_ref()
            .filter(|s| !s.is_empty())
            .context("--forward needs --forward-secret (or RAINSHADOW_BOT_FORWARD_SECRET)")?;
        let secret = Zeroizing::new(secret.as_bytes().to_vec());
        rainshadow_bot::forward(gw.clone(), Forward { url: url.clone(), secret, status: *forward_status });
        tracing::info!("forwarding events to {url}");
    }

    let listener = tokio::net::TcpListener::bind(listen).await.with_context(|| format!("listening on {listen}"))?;
    if !listen.ip().is_loopback() {
        tracing::warn!("the bot API listens on {listen}, beyond this machine: only the token guards it");
    }
    tracing::info!("bot API on http://{listen}");
    axum::serve(listener, rainshadow_bot::router(gw, token))
        .with_graceful_shutdown(async {
            shutdown_signal().await;
            tracing::info!("stopping");
        })
        .await?;
    Ok(())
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
    let mut s = std::net::TcpStream::connect_timeout(&addr, t).with_context(|| format!("connecting to {addr}"))?;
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

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
