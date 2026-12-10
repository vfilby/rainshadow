//! rainshadow-server binary: see SPEC.md §6 and the library docs.

use std::net::SocketAddr;

use anyhow::Context;
use clap::{Parser, Subcommand};
use rainshadow_proto::invite::CreateLink;
use rainshadow_server::{
    AppState, Clock, DEFAULT_NETWORK_IDLE_DAYS, DEFAULT_TTL_SECS, Db, SWEEP_INTERVAL,
    ServerConfig, SystemClock, mint_ticket, router, spawn_sweeper,
};

#[derive(Parser, Debug)]
#[command(name = "rainshadow-server", version, about = "rainshadow dead-drop relay")]
struct Args {
    /// Address to listen on.
    #[arg(long, default_value = "127.0.0.1:7878")]
    listen: SocketAddr,
    /// SQLite database path (":memory:" for a throwaway server).
    #[arg(long, default_value = "rainshadow.db", global = true)]
    db: String,
    /// Retention for entries, slots and key packages, in seconds (default 14 days).
    #[arg(long, default_value_t = DEFAULT_TTL_SECS)]
    ttl_secs: u64,
    /// Forget a network (and its keys) after this many days without a write.
    #[arg(long, default_value_t = DEFAULT_NETWORK_IDLE_DAYS)]
    network_idle_days: u64,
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
        /// The server's public base URL, as clients reach it.
        #[arg(long, default_value = "http://127.0.0.1:7878")]
        url: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();
    anyhow::ensure!(args.ttl_secs > 0, "--ttl-secs must be > 0");
    anyhow::ensure!(args.network_idle_days > 0, "--network-idle-days must be > 0");

    let db = Db::open(&args.db).with_context(|| format!("opening database {}", args.db))?;
    if let Some(Cmd::Ticket { url }) = args.cmd {
        anyhow::ensure!(args.db != ":memory:", "a ticket needs the server's --db");
        let ticket = mint_ticket(&db, SystemClock.now())?;
        let link = CreateLink::new(&url, &ticket).context("bad --url")?;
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
            network_idle_days: args.network_idle_days,
            debug_log_ids: args.debug_log_ids,
        },
        SystemClock,
    );
    let sweeper = spawn_sweeper(state.clone(), SWEEP_INTERVAL);

    let listener = tokio::net::TcpListener::bind(args.listen)
        .await
        .with_context(|| format!("binding {}", args.listen))?;
    tracing::info!(
        listen = %args.listen,
        ttl_secs = args.ttl_secs,
        "rainshadow-server listening (new networks need a ticket: rainshadow-server --db {} ticket --url <public url>)",
        args.db
    );
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    sweeper.abort();
    Ok(())
}
