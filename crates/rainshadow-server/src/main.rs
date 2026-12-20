//! rainshadow-server binary: see SPEC.md §6 and the library docs.
//!
//! Every option can also be set from the environment (`RAINSHADOW_*`), which is how the
//! container image is configured.

use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::Context;
use axum_server::tls_rustls::RustlsConfig;
use clap::{Parser, Subcommand};
use rainshadow_proto::invite::{CreateLink, server_url_security};
use rainshadow_server::{
    AppState, Clock, ConnectionLimit, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_IN_FLIGHT,
    DEFAULT_MAX_KEYED_IN_FLIGHT, DEFAULT_NETWORK_IDLE_DAYS, DEFAULT_TTL_SECS, Db,
    SWEEP_INTERVAL, ServerConfig, SystemClock, mint_ticket, router, spawn_sweeper,
};

/// Time a client gets to send a request's headers (HTTP/1), and for any connection to send
/// its first request once accepted; slower connections are dropped.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// HTTP/2: ping an idle connection this often, and drop it if the ping goes unanswered for
/// [`H2_KEEP_ALIVE_TIMEOUT`]. Without this an HTTP/2 connection that has sent one request
/// could sit open forever, holding its descriptor and TLS state.
const H2_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(30);
const H2_KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(20);
/// HTTP/2: requests one connection may have open at once. A client polls with one request
/// per server; this keeps one connection from holding a large share of a request pool.
const H2_MAX_CONCURRENT_STREAMS: u32 = 32;
/// Time in-flight requests get to finish after SIGTERM / Ctrl-C.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);
/// How often the TLS certificate files are checked for renewal.
const CERT_CHECK_INTERVAL: Duration = Duration::from_secs(3600);

#[derive(Parser, Debug)]
#[command(name = "rainshadow-server", version = rainshadow_version::LONG, about = "rainshadow dead-drop relay")]
struct Args {
    /// Address to listen on.
    #[arg(long, env = "RAINSHADOW_LISTEN", default_value = "127.0.0.1:7878", global = true)]
    listen: SocketAddr,
    /// SQLite database path (":memory:" for a throwaway server).
    #[arg(long, env = "RAINSHADOW_DB", default_value = "rainshadow.db", global = true)]
    db: String,
    /// Serve HTTPS with this PEM certificate chain (needs --tls-key). Without it the server
    /// speaks plain HTTP and must sit behind something that terminates TLS (Tailscale serve,
    /// a reverse proxy, a tunnel): clients only use plain HTTP to loopback addresses.
    #[arg(long, env = "RAINSHADOW_TLS_CERT", requires = "tls_key", global = true)]
    tls_cert: Option<PathBuf>,
    /// PEM private key for --tls-cert.
    #[arg(long, env = "RAINSHADOW_TLS_KEY", requires = "tls_cert", global = true)]
    tls_key: Option<PathBuf>,
    /// Retention for entries, slots and key packages, in seconds (default 14 days).
    #[arg(long, env = "RAINSHADOW_TTL_SECS", default_value_t = DEFAULT_TTL_SECS)]
    ttl_secs: u64,
    /// Forget a network (and its keys) after this many days without a write.
    #[arg(long, env = "RAINSHADOW_NETWORK_IDLE_DAYS", default_value_t = DEFAULT_NETWORK_IDLE_DAYS)]
    network_idle_days: u64,
    /// A request not answered within this many seconds gets 408.
    #[arg(long, env = "RAINSHADOW_REQUEST_TIMEOUT_SECS", default_value_t = 60)]
    request_timeout_secs: u64,
    /// Unauthenticated requests (reads, /info, network creation) handled at once; further
    /// ones are refused with 503.
    #[arg(long, env = "RAINSHADOW_MAX_IN_FLIGHT", default_value_t = DEFAULT_MAX_IN_FLIGHT)]
    max_in_flight: usize,
    /// Requests carrying a network or invite key handled at once: a separate pool, so a
    /// flood of anonymous requests can't stall members' writes.
    #[arg(long, env = "RAINSHADOW_MAX_KEYED_IN_FLIGHT", default_value_t = DEFAULT_MAX_KEYED_IN_FLIGHT)]
    max_keyed_in_flight: usize,
    /// Open connections at once, counting those still in the TLS handshake; further ones
    /// are closed as they arrive.
    #[arg(long, env = "RAINSHADOW_MAX_CONNECTIONS", default_value_t = DEFAULT_MAX_CONNECTIONS)]
    max_connections: usize,
    /// Push relays (base URLs, comma-separated) the server may post webhook wakes to
    /// (SPEC §8.12). Members register caps naming a relay; only these relays are called.
    /// Empty: webhook entries wake nobody.
    #[arg(long, env = "RAINSHADOW_PUSH_RELAYS", value_delimiter = ',', default_value = "")]
    push_relays: Vec<String>,
    /// Allow mailbox IDs in debug-level logs. Never enable this in production.
    #[arg(long)]
    debug_log_ids: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Mint a single-use network creation ticket, print its creation link and exit. Safe to
    /// run while the server is up (same --db). Give the link to whoever may create a network.
    Ticket {
        /// The server's public base URL as clients reach it, e.g. https://chat.example.org
        /// or https://rainshadow.tailnet-name.ts.net.
        #[arg(long, env = "RAINSHADOW_PUBLIC_URL")]
        url: String,
        /// Allow an http:// URL that isn't loopback. Clients refuse those unless they set
        /// RAINSHADOW_ALLOW_INSECURE_HTTP=1; for LAN demos only.
        #[arg(long)]
        allow_insecure_http: bool,
    },
    /// Check that the server at --listen answers, for container health checks. Exits 0 if
    /// it does.
    Health,
    /// Write a consistent copy of --db to DEST, safely while the server runs.
    Backup {
        /// Where to write the copy; must not exist yet.
        dest: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        // Colours only on a terminal; `docker logs` and journald get plain text.
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();
    let args = Args::parse();
    // One process-wide TLS provider: the listener builds its config with aws-lc-rs
    // explicitly, and the relay client (reqwest) takes the installed default.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    match &args.cmd {
        Some(Cmd::Health) => return health(&args),
        Some(Cmd::Backup { dest }) => {
            Db::backup(&args.db, dest)?;
            eprintln!("wrote {dest}");
            return Ok(());
        }
        _ => {}
    }

    anyhow::ensure!(args.ttl_secs > 0, "--ttl-secs must be > 0");
    anyhow::ensure!(args.network_idle_days > 0, "--network-idle-days must be > 0");
    anyhow::ensure!(args.request_timeout_secs > 0, "--request-timeout-secs must be > 0");
    anyhow::ensure!(args.max_connections > 0, "--max-connections must be > 0");

    let db = Db::open(&args.db).with_context(|| format!("opening database {}", args.db))?;
    if let Some(Cmd::Ticket {
        url,
        allow_insecure_http,
    }) = &args.cmd
    {
        anyhow::ensure!(args.db != ":memory:", "a ticket needs the server's --db");
        let (tls, loopback) = server_url_security(url).context("bad --url")?;
        anyhow::ensure!(
            tls || loopback || *allow_insecure_http,
            "--url must be https:// (clients won't use plain HTTP to {url}); put TLS in front \
             of the server or give it --tls-cert/--tls-key"
        );
        let ticket = mint_ticket(&db, SystemClock.now())?;
        let link = CreateLink::new(url, &ticket).context("bad --url")?;
        println!("{}", link.to_url());
        eprintln!(
            "single use, valid 30 days; {} unused ticket(s) on this server",
            db.ticket_count(SystemClock.now())?
        );
        return Ok(());
    }

    let state = AppState::new(
        db,
        ServerConfig {
            ttl_secs: args.ttl_secs,
            push_relays: args.push_relays.iter().map(|r| r.trim()).filter(|r| !r.is_empty()).map(str::to_string).collect(),
            network_idle_days: args.network_idle_days,
            debug_log_ids: args.debug_log_ids,
            request_timeout: Duration::from_secs(args.request_timeout_secs),
            max_in_flight: args.max_in_flight,
            max_keyed_in_flight: args.max_keyed_in_flight,
        },
        SystemClock,
    );
    let limit = ConnectionLimit::new(args.max_connections);
    let sweeper = spawn_sweeper(state.clone(), SWEEP_INTERVAL);
    let app = router(state).into_make_service();

    let handle = axum_server::Handle::new();
    tokio::spawn({
        let handle = handle.clone();
        async move {
            shutdown_signal().await;
            tracing::info!("shutting down");
            handle.graceful_shutdown(Some(SHUTDOWN_GRACE));
        }
    });

    let tls = match (&args.tls_cert, &args.tls_key) {
        (Some(cert), Some(key)) => Some((cert.clone(), key.clone())),
        _ => None,
    };
    tracing::info!(
        version = rainshadow_version::LONG,
        listen = %args.listen,
        tls = tls.is_some(),
        ttl_secs = args.ttl_secs,
        "rainshadow-server listening (new networks need a ticket: rainshadow-server ticket --url <public url>)",
    );
    let served = match tls {
        Some((cert, key)) => {
            let config = RustlsConfig::from_config(tls_config(&cert, &key)?);
            let reloader = tokio::spawn(reload_certs(config.clone(), cert, key));
            let mut server = axum_server::bind_rustls(args.listen, config)
                .map(|tls| tls.acceptor(limit))
                .handle(handle)
                .first_request_timeout(HEADER_READ_TIMEOUT);
            tune(server.http_builder());
            let r = server.serve(app).await;
            reloader.abort();
            r
        }
        None => {
            let mut server = axum_server::bind(args.listen)
                .acceptor(limit)
                .handle(handle)
                .first_request_timeout(HEADER_READ_TIMEOUT);
            tune(server.http_builder());
            server.serve(app).await
        }
    };
    sweeper.abort();
    served.with_context(|| format!("serving on {}", args.listen))
}

/// Protocol timeouts (SPEC §6.5). HTTP/1 drops a connection whose request headers take
/// longer than [`HEADER_READ_TIMEOUT`]; HTTP/2 has no such phase, so it gets keep-alive
/// pings instead, and a cap on streams per connection. The server's `first_request_timeout`
/// covers both: a connection that completes its handshake and then says nothing is dropped
/// after the same [`HEADER_READ_TIMEOUT`].
fn tune(b: &mut hyper_util::server::conn::auto::Builder<hyper_util::rt::TokioExecutor>) {
    b.http1()
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT);
    b.http2()
        .timer(hyper_util::rt::TokioTimer::new())
        .keep_alive_interval(Some(H2_KEEP_ALIVE_INTERVAL))
        .keep_alive_timeout(H2_KEEP_ALIVE_TIMEOUT)
        .max_concurrent_streams(Some(H2_MAX_CONCURRENT_STREAMS));
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// TLS 1.3 only, from PEM files, preferring the post-quantum hybrid key exchange
/// (X25519MLKEM768) the clients offer first.
fn tls_config(cert: &Path, key: &Path) -> anyhow::Result<Arc<rustls::ServerConfig>> {
    use rustls::crypto::aws_lc_rs::{self as provider, kx_group};
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs = CertificateDer::pem_file_iter(cert)
        .with_context(|| format!("reading {}", cert.display()))?
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("parsing {}", cert.display()))?;
    anyhow::ensure!(!certs.is_empty(), "no certificate in {}", cert.display());
    let key = PrivateKeyDer::from_pem_file(key)
        .with_context(|| format!("reading key {}", key.display()))?;
    let mut p = provider::default_provider();
    p.kx_groups = vec![kx_group::X25519MLKEM768, kx_group::X25519, kx_group::SECP256R1];
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(p))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("certificate and key don't match")?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

fn mtimes(cert: &Path, key: &Path) -> Option<(SystemTime, SystemTime)> {
    let m = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    Some((m(cert)?, m(key)?))
}

/// Picks up renewed certificates (Let's Encrypt, `tailscale cert`) without a restart. A
/// renewal that doesn't parse is logged and the old certificate stays in use.
async fn reload_certs(config: RustlsConfig, cert: PathBuf, key: PathBuf) {
    let mut seen = mtimes(&cert, &key);
    let mut tick = tokio::time::interval(CERT_CHECK_INTERVAL);
    tick.tick().await;
    loop {
        tick.tick().await;
        let now = mtimes(&cert, &key);
        if now.is_none() || now == seen {
            continue;
        }
        match tls_config(&cert, &key) {
            Ok(c) => {
                config.reload_from_config(c);
                seen = now;
                tracing::info!("reloaded TLS certificate");
            }
            Err(e) => tracing::warn!("TLS certificate changed but can't be loaded: {e:#}"),
        }
    }
}

/// Connects to --listen (an unspecified address means this host). Over plain HTTP it also
/// checks that `/v2/info` answers 200; with TLS a completed TCP connect has to do.
fn health(args: &Args) -> anyhow::Result<()> {
    use std::io::{Read, Write};
    let mut addr = args.listen;
    if addr.ip().is_unspecified() {
        addr.set_ip(match addr {
            SocketAddr::V4(_) => [127, 0, 0, 1].into(),
            SocketAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
        });
    }
    let t = Duration::from_secs(3);
    let mut s = TcpStream::connect_timeout(&addr, t).with_context(|| format!("connecting to {addr}"))?;
    if args.tls_cert.is_some() {
        return Ok(());
    }
    s.set_read_timeout(Some(t))?;
    s.set_write_timeout(Some(t))?;
    s.write_all(b"GET /v2/info HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut head = [0u8; 12];
    s.read_exact(&mut head)?;
    anyhow::ensure!(
        head.starts_with(b"HTTP/1.") && &head[9..12] == b"200",
        "unexpected answer: {}",
        String::from_utf8_lossy(&head)
    );
    Ok(())
}
