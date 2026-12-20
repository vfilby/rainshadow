//! `rainshadow-hook`: deliver webhooks into a rainshadow channel (SPEC §8.12).
//!
//! `send` seals one payload and hands it in: for scripts, cron jobs and CI steps, where the
//! thing that has the payload can run a command. `serve` listens for plain webhooks from a
//! provider that can only POST to a URL (Grafana, Alertmanager, GitHub without Actions) and
//! seals each one. Either way the server stores only what this program sealed.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Context;
use clap::{Parser, Subcommand};
use rainshadow_hook::Sealer;
use rainshadow_hook::serve::{Gate, router};
use rainshadow_proto::hook::{HookBody, MAX_HOOK_BODY};
use rainshadow_proto::invite::HookLink;

#[derive(Parser, Debug)]
#[command(name = "rainshadow-hook", version = rainshadow_version::LONG, about = "deliver webhooks into a rainshadow channel")]
struct Args {
    /// The hook link from `/hook add` (rainshadow://…/hook?…). Whoever holds it can post.
    #[arg(long, env = "RAINSHADOW_HOOK_LINK", global = true, hide_env_values = true)]
    link: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Seal one payload and deliver it.
    Send {
        /// A line of text (`{"text": …}` to the channel).
        #[arg(long, conflicts_with_all = ["file", "stdin"])]
        text: Option<String>,
        /// A file to send as the body.
        #[arg(long, conflicts_with = "stdin")]
        file: Option<String>,
        /// Read the body from standard input.
        #[arg(long)]
        stdin: bool,
        /// The body's content type (default: application/json for --text, guessed for --file).
        #[arg(long)]
        content_type: Option<String>,
        /// A header to carry along, `Name: value` or `Name=value` (e.g. `X-GitHub-Event=push`
        /// so the channel formats it as a GitHub event). Repeatable.
        #[arg(long = "header", short = 'H')]
        headers: Vec<String>,
    },
    /// Listen for plain webhooks and seal each one.
    Serve {
        /// Address to listen on.
        #[arg(long, env = "RAINSHADOW_HOOK_LISTEN", default_value = "127.0.0.1:8787")]
        listen: SocketAddr,
        /// Only take requests whose `X-Hub-Signature-256` (GitHub, Gitea, Forgejo) is the
        /// HMAC of the body with this secret. Strongly advised: without it anyone who finds
        /// this address can post into the channel.
        #[arg(long, env = "RAINSHADOW_HOOK_SECRET", hide_env_values = true)]
        secret: Option<String>,
        /// Also take requests that carry this bearer token (`Authorization: Bearer …`), for
        /// providers that can't sign (Grafana, Alertmanager).
        #[arg(long, env = "RAINSHADOW_HOOK_BEARER", hide_env_values = true)]
        bearer: Option<String>,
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
    let link = args
        .link
        .as_deref()
        .context("a hook link is needed: --link rainshadow://…/hook?… or RAINSHADOW_HOOK_LINK")?;
    let link = HookLink::parse(link).context("bad hook link")?;
    let sealer = Arc::new(Sealer::new(link)?);
    match args.cmd {
        Cmd::Send { text, file, stdin, content_type, headers } => {
            let (body, ct) = match (text, file, stdin) {
                (Some(t), _, _) => (serde_json::json!({ "text": t }).to_string().into_bytes(), "application/json".to_string()),
                (None, Some(f), _) => {
                    let bytes = std::fs::read(&f).with_context(|| format!("reading {f}"))?;
                    let guess = if f.ends_with(".json") {
                        "application/json"
                    } else if f.ends_with(".txt") || f.ends_with(".md") {
                        "text/plain"
                    } else {
                        "application/octet-stream"
                    };
                    (bytes, guess.to_string())
                }
                (None, None, true) => {
                    let mut buf = Vec::new();
                    std::io::Read::read_to_end(&mut std::io::stdin(), &mut buf)?;
                    (buf, "text/plain".to_string())
                }
                (None, None, false) => anyhow::bail!("give the payload with --text, --file or --stdin"),
            };
            anyhow::ensure!(body.len() <= MAX_HOOK_BODY, "the body is over {MAX_HOOK_BODY} bytes");
            let ct = content_type.unwrap_or(ct);
            let mut hdrs = Vec::new();
            for h in headers {
                let (k, v) = h
                    .split_once(':')
                    .or_else(|| h.split_once('='))
                    .with_context(|| format!("a header is `Name: value`, not {h:?}"))?;
                hdrs.push((k.trim().to_string(), v.trim().to_string()));
            }
            let body = HookBody::new(ct, hdrs, body);
            let d = sealer.deliver(&body).await?;
            eprintln!("delivered (seq {} at pointer {})", d.seq, d.counter);
            Ok(())
        }
        Cmd::Serve { listen, secret, bearer } => {
            if secret.is_none() && bearer.is_none() {
                tracing::warn!("no --secret and no --bearer: anyone who reaches {listen} can post into the channel");
            }
            let open = secret.is_none() && bearer.is_none();
            let app = router(Gate { sealer, secret: secret.map(String::into_bytes), bearer, open });
            let listener = tokio::net::TcpListener::bind(listen).await.with_context(|| format!("listening on {listen}"))?;
            tracing::info!(%listen, "rainshadow-hook serving; point the provider's webhook URL here");
            axum::serve(listener, app).await?;
            Ok(())
        }
    }
}
