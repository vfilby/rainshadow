//! rookery: weechat-style terminal client (SPEC.md §10).
//!
//! `rookery --fake` runs against canned data (no server, no crypto) for UI work.

mod app;
mod backend;
mod banner;
mod command;
mod fake;
mod format;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use crossterm::event::{Event as TermEvent, EventStream};
use futures::StreamExt;
use rookery_core::{Client, ClientConfig};
use tokio::sync::broadcast::error::RecvError;

use crate::app::App;
use crate::backend::Backend;

#[derive(Parser, Debug)]
#[command(name = "rookery", version, about = "rookery: E2EE dead-drop chat, IRC style")]
struct Args {
    /// Local state directory (default: ~/Library/Application Support/rookery).
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Mailbox poll interval in milliseconds.
    #[arg(long, default_value_t = 2000)]
    poll_ms: u64,
    /// Run against an in-memory fake flock (no server, no crypto). For UI development.
    #[arg(long)]
    fake: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let backend: Arc<dyn Backend> = if args.fake {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as u64;
        Arc::new(fake::FakeBackend::new(now - 3_600_000, true))
    } else {
        let mut cfg = ClientConfig::new(args.data_dir.unwrap_or_else(ClientConfig::default_data_dir));
        cfg.poll_interval = Duration::from_millis(args.poll_ms);
        let client = Client::open(cfg).await.context("opening local state")?;
        Arc::new(client)
    };

    let tz = chrono::Local::now().offset().local_minus_utc();
    let mut rx = backend.subscribe();
    backend.start();
    let mut app = App::new(backend.clone(), tz).await;

    let mut term = ratatui::init();
    // Bracketed paste: a pasted invite link arrives as one event instead of keystrokes,
    // so embedded newlines don't submit the line early.
    crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste).ok();
    let res = run(&mut term, &mut app, &mut rx).await;
    crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste).ok();
    ratatui::restore();
    backend.shutdown().await.ok();
    res
}

async fn run(
    term: &mut ratatui::DefaultTerminal,
    app: &mut App,
    rx: &mut tokio::sync::broadcast::Receiver<rookery_core::Event>,
) -> anyhow::Result<()> {
    let mut keys = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut rx_open = true;
    loop {
        app.sync().await;
        term.draw(|f| ui::draw(f, app))?;
        tokio::select! {
            ev = keys.next() => match ev {
                Some(Ok(TermEvent::Key(k))) => {
                    if let Some(line) = app.on_key(k) {
                        app.submit(&line).await;
                        if app.drain(rx) { app.reload().await; }
                    }
                }
                Some(Ok(TermEvent::Paste(text))) => app.on_paste(&text),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(e.into()),
                None => break,
            },
            r = rx.recv(), if rx_open => match r {
                Ok(ev) => {
                    app.on_event(ev);
                    if app.drain(rx) { app.reload().await; }
                }
                Err(RecvError::Lagged(_)) => app.reload().await,
                Err(RecvError::Closed) => rx_open = false,
            },
            _ = tick.tick() => {}
        }
        if app.quit {
            break;
        }
    }
    Ok(())
}
