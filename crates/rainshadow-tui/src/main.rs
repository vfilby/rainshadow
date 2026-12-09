//! rainshadow: weechat-style terminal client (SPEC.md §10).
//!
//! `rainshadow --fake` runs against canned data (no server, no crypto) for UI work;
//! `--fake-empty` starts that fake with nothing set up (first-run view).

mod app;
mod backend;
mod banner;
mod command;
mod config;
mod fake;
mod format;
mod help;
mod palette;
mod ui;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use crossterm::event::{Event as TermEvent, EventStream};
use futures::StreamExt;
use rainshadow_core::{Client, ClientConfig, ClientError};
use tokio::sync::broadcast::error::RecvError;

use crate::app::App;
use crate::backend::Backend;
use crate::config::Store;

#[derive(Parser, Debug)]
#[command(name = "rainshadow", version, about = "rainshadow: E2EE dead-drop chat, IRC style")]
struct Args {
    /// Local state directory (default: ~/Library/Application Support/rainshadow). The TUI's
    /// own settings live there too, in tui.conf.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Mailbox poll interval in milliseconds.
    #[arg(long, default_value_t = 2000)]
    poll_ms: u64,
    /// Run against an in-memory fake flock (no server, no crypto). For UI development.
    #[arg(long)]
    fake: bool,
    /// Like --fake, but with nothing set up yet (the first-run view).
    #[arg(long)]
    fake_empty: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let fake = args.fake || args.fake_empty;
    let backend: Arc<dyn Backend> = if fake {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as u64;
        if args.fake_empty {
            Arc::new(fake::FakeBackend::empty(now, true))
        } else {
            Arc::new(fake::FakeBackend::new(now - 3_600_000, true))
        }
    } else {
        let dir = args.data_dir.clone().unwrap_or_else(ClientConfig::default_data_dir);
        let mut cfg = ClientConfig::new(dir.clone());
        cfg.poll_interval = Duration::from_millis(args.poll_ms);
        match Client::open(cfg).await {
            Ok(c) => Arc::new(c),
            Err(e) => {
                // Before raw mode, so this is a normal message on the terminal. The core's
                // Locked message already says which pid holds it and what to do.
                match e {
                    ClientError::Locked(msg) => eprintln!("rainshadow: {msg}"),
                    e => eprintln!("rainshadow: can't open {}: {e}", dir.display()),
                }
                std::process::exit(1);
            }
        }
    };
    // Settings: the data dir for real use; the fake only persists with an explicit --data-dir.
    let store = match (fake, &args.data_dir) {
        (true, None) => Store::new(None),
        (_, Some(d)) => Store::new(Some(d.clone())),
        (false, None) => Store::new(Some(ClientConfig::default_data_dir())),
    };

    let tz = chrono::Local::now().offset().local_minus_utc();
    let mut rx = backend.subscribe();
    backend.start();
    let mut app = App::new(backend.clone(), tz, store).await;

    let mut term = ratatui::init();
    // Bracketed paste: a pasted invite link arrives as one event instead of keystrokes,
    // so embedded newlines don't submit the line early.
    crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste).ok();
    set_mouse(app.cfg.mouse);
    let res = run(&mut term, &mut app, &mut rx).await;
    set_mouse(false);
    crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste).ok();
    ratatui::restore();
    backend.shutdown().await.ok();
    res
}

fn set_mouse(on: bool) {
    let mut out = std::io::stdout();
    let _ = if on {
        crossterm::execute!(out, crossterm::event::EnableMouseCapture)
    } else {
        crossterm::execute!(out, crossterm::event::DisableMouseCapture)
    };
}

async fn run(
    term: &mut ratatui::DefaultTerminal,
    app: &mut App,
    rx: &mut tokio::sync::broadcast::Receiver<rainshadow_core::Event>,
) -> anyhow::Result<()> {
    let mut keys = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut rx_open = true;
    loop {
        app.sync().await;
        term.draw(|f| ui::draw(f, app))?;
        if app.take_bell() {
            // BEL: the terminal beeps or flags it (tmux shows `!` on the window).
            let mut out = std::io::stdout();
            let _ = out.write_all(b"\x07").and_then(|_| out.flush());
        }
        if let Some(on) = app.mouse_changed.take() {
            set_mouse(on);
        }
        tokio::select! {
            ev = keys.next() => match ev {
                Some(Ok(TermEvent::Key(k))) => {
                    if let Some(line) = app.on_key(k) {
                        app.submit(&line).await;
                        if app.drain(rx) { app.reload().await; }
                    }
                }
                Some(Ok(TermEvent::Paste(text))) => app.on_paste(&text),
                Some(Ok(TermEvent::Mouse(m))) => {
                    app.on_mouse(m);
                    if let Some(line) = app.take_queued_line() {
                        app.submit(&line).await;
                        if app.drain(rx) { app.reload().await; }
                    }
                }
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
