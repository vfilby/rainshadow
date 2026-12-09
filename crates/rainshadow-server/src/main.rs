//! rainshadow-server binary: see SPEC.md §6 and the library docs.

use std::net::SocketAddr;

use anyhow::Context;
use clap::Parser;
use rainshadow_server::{
    AppState, DEFAULT_TTL_SECS, Db, META_WRITE_TOKEN, SWEEP_INTERVAL, ServerConfig, SystemClock,
    generate_token, router, spawn_sweeper,
};

#[derive(Parser, Debug)]
#[command(name = "rainshadow-server", version, about = "rainshadow dead-drop relay")]
struct Args {
    /// Address to listen on.
    #[arg(long, default_value = "127.0.0.1:7878")]
    listen: SocketAddr,
    /// SQLite database path (":memory:" for a throwaway server).
    #[arg(long, default_value = "rainshadow.db")]
    db: String,
    /// Retention for entries, slots and key packages, in seconds (default 14 days).
    #[arg(long, default_value_t = DEFAULT_TTL_SECS)]
    ttl_secs: u64,
    /// Write token clients must present. If omitted, a token is generated on first start,
    /// stored in the database and printed once.
    #[arg(long, env = "RAINSHADOW_WRITE_TOKEN")]
    write_token: Option<String>,
    /// Print the stored write token and keep running.
    #[arg(long)]
    show_token: bool,
    /// Allow mailbox IDs in debug-level logs. Never enable this in production.
    #[arg(long)]
    debug_log_ids: bool,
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

    let db = Db::open(&args.db).with_context(|| format!("opening database {}", args.db))?;
    let write_token = match args.write_token {
        Some(t) => {
            anyhow::ensure!(!t.is_empty(), "--write-token must not be empty");
            t
        }
        None => match db.meta_get(META_WRITE_TOKEN)? {
            Some(t) => {
                if args.show_token {
                    println!("write token: {t}");
                }
                t
            }
            None => {
                let t = generate_token();
                db.meta_set(META_WRITE_TOKEN, &t)?;
                println!("generated write token (shown once; --show-token to print again): {t}");
                t
            }
        },
    };

    let state = AppState::new(
        db,
        ServerConfig {
            write_token,
            ttl_secs: args.ttl_secs,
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
        "rainshadow-server listening"
    );
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    sweeper.abort();
    Ok(())
}
