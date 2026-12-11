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
mod theme;
mod trust;
mod ui;
mod unlock;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use crossterm::event::{Event as TermEvent, EventStream};
use futures::StreamExt;
use rainshadow_core::atrest;
use rainshadow_core::{Client, ClientConfig, ClientError};
use tokio::sync::broadcast::error::RecvError;

use crate::app::App;
use crate::backend::Backend;
use crate::config::Store;

#[derive(Parser, Debug)]
#[command(name = "rainshadow", version = rainshadow_version::LONG, about = "rainshadow: E2EE dead-drop chat, IRC style")]
struct Args {
    /// Local state directory (default: ~/Library/Application Support/rainshadow). The TUI's
    /// own settings live there too, in tui.conf.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Mailbox poll interval in milliseconds.
    #[arg(long, default_value_t = 2000)]
    poll_ms: u64,
    /// Run against an in-memory fake pod (no server, no crypto). For UI development.
    #[arg(long)]
    fake: bool,
    /// Like --fake, but with nothing set up yet (the first-run view).
    #[arg(long)]
    fake_empty: bool,
    /// Encrypted data dir: run this shell command and use its output as the passcode instead
    /// of prompting (e.g. "op read op://Private/rainshadow/password").
    #[arg(long, value_name = "CMD")]
    passcode_cmd: Option<String>,
    /// Encrypt the data dir with a new passcode (asked twice), then exit.
    #[arg(long, conflicts_with_all = ["change_passcode", "decrypt", "fake", "fake_empty"])]
    encrypt: bool,
    /// Change the passcode of an encrypted data dir, then exit.
    #[arg(long, conflicts_with_all = ["decrypt", "fake", "fake_empty"])]
    change_passcode: bool,
    /// Decrypt the data dir back to plaintext files, then exit.
    #[arg(long, conflicts_with_all = ["fake", "fake_empty"])]
    decrypt: bool,
    /// With --encrypt / --change-passcode, or on first run: take the new passcode from this
    /// command's output.
    #[arg(long, value_name = "CMD")]
    new_passcode_cmd: Option<String>,
    /// On first run, keep the new data dir in plaintext files instead of encrypting it.
    /// Anyone who can read your account's files or backups can then read your history.
    #[arg(long, conflicts_with_all = ["encrypt", "change_passcode", "decrypt", "fake", "fake_empty"])]
    no_encrypt: bool,
}

impl Args {
    fn maintenance(&self) -> Option<unlock::Maintenance> {
        use unlock::Maintenance::*;
        [(self.encrypt, Encrypt), (self.change_passcode, ChangePasscode), (self.decrypt, Decrypt)]
            .into_iter()
            .find_map(|(on, m)| on.then_some(m))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    theme::init_from_env();

    let fake = args.fake || args.fake_empty;
    let mut data_key = None;
    let backend: Arc<dyn Backend> = if fake {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as u64;
        if args.fake_empty {
            Arc::new(fake::FakeBackend::empty(now, true))
        } else {
            Arc::new(fake::FakeBackend::new(now - 3_600_000, true))
        }
    } else {
        let dir = args.data_dir.clone().unwrap_or_else(ClientConfig::default_data_dir);
        // Before raw mode, so these are normal messages on the terminal. The core's Locked
        // message already says which pid holds it and what to do.
        let fail = |e: ClientError| -> ! {
            match e {
                ClientError::Locked(msg) => eprintln!("rainshadow: {msg}"),
                e => eprintln!("rainshadow: can't open {}: {e}", dir.display()),
            }
            std::process::exit(1);
        };
        // SPEC §9.1: an encrypted dir needs its passcode before anything starts.
        let status = atrest::inspect(&dir).unwrap_or_else(|e| fail(e));
        if let Some(m) = args.maintenance() {
            // Say so before asking for a passcode that wouldn't be used.
            if let Err(e) = unlock::check(m, &dir, status.is_encrypted()) {
                eprintln!("rainshadow: {e:#}");
                std::process::exit(1);
            }
        }
        let passcode = if status.is_encrypted() {
            match unlock::unlock(&dir, args.passcode_cmd.as_deref()) {
                Ok((key, p)) => {
                    data_key = Some(key);
                    Some(p)
                }
                Err(e) => {
                    eprintln!("rainshadow: {}: {e:#}", dir.display());
                    std::process::exit(1);
                }
            }
        } else if args.maintenance().is_none()
            && !args.no_encrypt
            && atrest::is_new(&dir).unwrap_or_else(|e| fail(e))
        {
            // First run: a new data dir starts encrypted (SPEC §9.1).
            match first_run_encrypt(&dir, args.new_passcode_cmd.as_deref()) {
                Ok((key, p)) => {
                    data_key = Some(key);
                    Some(p)
                }
                Err(e) => {
                    eprintln!("rainshadow: {e:#}");
                    eprintln!(
                        "  (a new data dir is encrypted: --new-passcode-cmd supplies its passcode, \
                         --no-encrypt keeps it in plaintext files instead)"
                    );
                    std::process::exit(1);
                }
            }
        } else {
            None
        };
        let mut cfg = ClientConfig::new(dir.clone());
        cfg.poll_interval = Duration::from_millis(args.poll_ms);
        cfg.data_key = data_key.clone();
        let client = Client::open(cfg).await.unwrap_or_else(|e| fail(e));
        // My other devices list this one by the computer's name until `/device name`.
        if let Some(name) = rainshadow_core::computer_name() {
            let _ = client.suggest_device_name(&name).await;
        }
        if let Some(m) = args.maintenance() {
            let r = unlock::run(m, &client, &dir, passcode.as_ref(), args.new_passcode_cmd.as_deref()).await;
            client.shutdown().await.ok();
            if let Err(e) = r {
                eprintln!("rainshadow: {e:#}");
                std::process::exit(1);
            }
            return Ok(());
        }
        drop(passcode);
        Arc::new(client)
    };
    // Settings: the data dir for real use; the fake only persists with an explicit --data-dir.
    let store = match (fake, &args.data_dir) {
        (true, None) => Store::new(None),
        (_, Some(d)) => Store::new(Some(d.clone())),
        (false, None) => Store::new(Some(ClientConfig::default_data_dir())),
    }
    .with_key(data_key);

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

/// Creates the new data dir `dir` encrypted under a passcode chosen now.
fn first_run_encrypt(
    dir: &std::path::Path,
    new_cmd: Option<&str>,
) -> anyhow::Result<(atrest::DataKey, unlock::Passcode)> {
    if new_cmd.is_none() {
        println!("rainshadow keeps its data in {}, encrypted with a passcode.", dir.display());
        println!("  You'll need it every time rainshadow starts. There is no way to recover");
        println!("  the data without it.");
    }
    let p = unlock::new_passcode(new_cmd)?;
    let key = atrest::create_encrypted(dir, &p, atrest::KdfParams::DEFAULT)?;
    Ok((key, p))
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
    let mut jobs = app.jobs_rx.take().expect("jobs receiver");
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
            Some(r) = jobs.recv() => app.on_job(r),
            _ = tick.tick() => {}
        }
        if app.quit {
            break;
        }
    }
    Ok(())
}
