//! The bridge contract (GUI.md §7): Tauri commands that mirror `rookery_core::api`, plus
//! forwarding of core events to the webview on one channel, [`EVENT_CHANNEL`].
//!
//! * Commands are thin: convert DTOs → core types, call the [`Client`], convert back.
//!   No business logic lives here; anything both clients need belongs in `rookery-core`
//!   (or `rookery-commands` for input parsing) so the TUI gets it too.
//! * JS names are the Rust names (snake_case); arguments are camelCase on the JS side
//!   (Tauri's default), e.g. `invoke("send", { buffer, text, replyTo })`.
//! * Every command returns `Result<T, ErrorDto>`.
//!
//! Changing anything here is a contract change: update `src/lib/api/backend.ts`, the mock,
//! and regenerate bindings (see `dto.rs`).

use std::path::PathBuf;

use rookery_commands::Command;
use rookery_core::{BufferId, Client};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::broadcast::error::RecvError;

use crate::dto::*;

/// The single event channel the webview listens on (`listen("rookery://event", …)`).
pub const EVENT_CHANNEL: &str = "rookery://event";

/// Managed Tauri state.
pub struct AppState {
    pub client: Client,
    pub data_dir: PathBuf,
    pub poll_ms: u64,
}

type R<T> = Result<T, ErrorDto>;

fn buf(b: &BufferRef) -> R<BufferId> {
    BufferId::try_from(b)
}

/// Forward every core event to the webview until the client shuts down.
/// On lag (receiver fell behind) emit `Resync` so the UI re-queries state.
pub fn spawn_event_forwarder(app: AppHandle, client: &Client) {
    let mut rx = client.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            let dto = match rx.recv().await {
                Ok(ev) => EventDto::from(&ev),
                Err(RecvError::Lagged(_)) => EventDto::Resync,
                Err(RecvError::Closed) => break,
            };
            let _ = app.emit(EVENT_CHANNEL, dto);
        }
    });
}

// ----- app -----

#[tauri::command]
pub async fn app_info(state: State<'_, AppState>) -> R<AppInfoDto> {
    Ok(AppInfoDto {
        version: env!("CARGO_PKG_VERSION").into(),
        data_dir: state.data_dir.display().to_string(),
        poll_ms: state.poll_ms,
    })
}

/// Parse a composer line with the shared slash-command parser (same as the TUI).
/// Errors: kind `empty` for blank input, `usage` with the usage text otherwise.
#[tauri::command]
pub async fn parse_command(input: String) -> R<Command> {
    rookery_commands::parse(&input).map_err(|m| ErrorDto {
        kind: if m.is_empty() { "empty" } else { "usage" }.into(),
        message: m,
    })
}

/// Command names and usage lines, for autocomplete and /help.
#[tauri::command]
pub async fn command_help() -> R<Vec<(String, String)>> {
    Ok(rookery_commands::HELP
        .iter()
        .map(|(n, u)| (n.to_string(), u.to_string()))
        .collect())
}

/// Run one poll pass now (the background poller runs anyway).
#[tauri::command]
pub async fn poll_now(state: State<'_, AppState>) -> R<()> {
    state.client.poll_once().await?;
    Ok(())
}

// ----- servers -----

#[tauri::command]
pub async fn servers(state: State<'_, AppState>) -> R<Vec<ServerDto>> {
    Ok(state.client.servers().await.iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn add_server(state: State<'_, AppState>, url: String, token: String) -> R<ServerDto> {
    Ok((&state.client.add_server(url.trim(), token.trim()).await?).into())
}

// ----- networks -----

#[tauri::command]
pub async fn networks(state: State<'_, AppState>) -> R<Vec<NetworkDto>> {
    Ok(state.client.networks().await.iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn create_network(
    state: State<'_, AppState>,
    server_url: Option<String>,
    name: String,
    nick: String,
) -> R<String> {
    let id = state
        .client
        .create_network(server_url.as_deref(), &name, &nick)
        .await?;
    Ok(network_to_str(&id))
}

/// Returns the `rookery://` link. The webview shows it with a Copy button.
#[tauri::command]
pub async fn create_invite(state: State<'_, AppState>, network: String) -> R<String> {
    Ok(state.client.create_invite(network_from_str(&network)?).await?)
}

/// Tolerant of pasted, wrapped links (whitespace and box-drawing characters are stripped).
#[tauri::command]
pub async fn join_network(state: State<'_, AppState>, link: String, nick: String) -> R<()> {
    let link = rookery_commands::clean_link(&link);
    state.client.join_network(&link, nick.trim()).await?;
    Ok(())
}

#[tauri::command]
pub async fn set_nick(state: State<'_, AppState>, network: String, nick: String) -> R<()> {
    state.client.set_nick(network_from_str(&network)?, &nick).await?;
    Ok(())
}

#[tauri::command]
pub async fn set_op(state: State<'_, AppState>, network: String, nick: String, grant: bool) -> R<()> {
    state.client.set_op(network_from_str(&network)?, &nick, grant).await?;
    Ok(())
}

// ----- channels -----

#[tauri::command]
pub async fn list_channels(state: State<'_, AppState>, network: String) -> R<Vec<ChannelDto>> {
    Ok(state
        .client
        .list_channels(network_from_str(&network)?)
        .await?
        .iter()
        .map(Into::into)
        .collect())
}

#[tauri::command]
pub async fn create_channel(
    state: State<'_, AppState>,
    network: String,
    name: String,
    invite_only: bool,
) -> R<BufferRef> {
    let b = state
        .client
        .create_channel(network_from_str(&network)?, &name, invite_only)
        .await?;
    Ok((&b).into())
}

#[tauri::command]
pub async fn join_channel(state: State<'_, AppState>, network: String, name: String) -> R<BufferRef> {
    let b = state.client.join_channel(network_from_str(&network)?, &name).await?;
    Ok((&b).into())
}

#[tauri::command]
pub async fn invite(state: State<'_, AppState>, channel: BufferRef, nick: String) -> R<()> {
    state.client.invite(&buf(&channel)?, &nick).await?;
    Ok(())
}

#[tauri::command]
pub async fn part(state: State<'_, AppState>, buffer: BufferRef, reason: Option<String>) -> R<()> {
    state.client.part(&buf(&buffer)?, reason.as_deref()).await?;
    Ok(())
}

#[tauri::command]
pub async fn set_topic(state: State<'_, AppState>, channel: BufferRef, topic: String) -> R<()> {
    state.client.set_topic(&buf(&channel)?, &topic).await?;
    Ok(())
}

// ----- queries -----

#[tauri::command]
pub async fn open_query(state: State<'_, AppState>, network: String, nick: String) -> R<BufferRef> {
    let b = state.client.open_query(network_from_str(&network)?, &nick).await?;
    Ok((&b).into())
}

// ----- messages -----

/// `reply_to`: full 64-hex msgid (resolve prefixes with `resolve_msgid` first).
#[tauri::command]
pub async fn send(
    state: State<'_, AppState>,
    buffer: BufferRef,
    text: String,
    reply_to: Option<String>,
) -> R<String> {
    let reply_to = reply_to.as_deref().map(msgid_from_str).transpose()?;
    Ok(state.client.send(&buf(&buffer)?, &text, reply_to).await?.to_hex())
}

#[tauri::command]
pub async fn send_action(
    state: State<'_, AppState>,
    buffer: BufferRef,
    text: String,
    reply_to: Option<String>,
) -> R<String> {
    let reply_to = reply_to.as_deref().map(msgid_from_str).transpose()?;
    Ok(state.client.send_action(&buf(&buffer)?, &text, reply_to).await?.to_hex())
}

#[tauri::command]
pub async fn edit(state: State<'_, AppState>, buffer: BufferRef, target: String, text: String) -> R<()> {
    state.client.edit(&buf(&buffer)?, msgid_from_str(&target)?, &text).await?;
    Ok(())
}

#[tauri::command]
pub async fn react(
    state: State<'_, AppState>,
    buffer: BufferRef,
    target: String,
    emoji: String,
    remove: bool,
) -> R<()> {
    state
        .client
        .react(&buf(&buffer)?, msgid_from_str(&target)?, &emoji, remove)
        .await?;
    Ok(())
}

// ----- local state -----

#[tauri::command]
pub async fn buffers(state: State<'_, AppState>) -> R<Vec<BufferDto>> {
    Ok(state.client.buffers().await.iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn mark_read(state: State<'_, AppState>, buffer: BufferRef) -> R<()> {
    state.client.mark_read(&buf(&buffer)?).await;
    Ok(())
}

#[tauri::command]
pub async fn names(state: State<'_, AppState>, buffer: BufferRef) -> R<Vec<MemberDto>> {
    Ok(state.client.names(&buf(&buffer)?).await?.iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn whois(state: State<'_, AppState>, network: String, nick: String) -> R<MemberDto> {
    Ok((&state.client.whois(network_from_str(&network)?, &nick).await?).into())
}

#[tauri::command]
pub async fn history(state: State<'_, AppState>, buffer: BufferRef, limit: usize) -> R<Vec<ChatLineDto>> {
    Ok(state
        .client
        .history(&buf(&buffer)?, limit)
        .await?
        .iter()
        .map(Into::into)
        .collect())
}

#[tauri::command]
pub async fn thread(state: State<'_, AppState>, buffer: BufferRef, root: String) -> R<Vec<ChatLineDto>> {
    Ok(state
        .client
        .thread(&buf(&buffer)?, msgid_from_str(&root)?)
        .await?
        .iter()
        .map(Into::into)
        .collect())
}

/// Resolve a hex prefix (≥ 4 chars) to a full msgid.
#[tauri::command]
pub async fn resolve_msgid(state: State<'_, AppState>, buffer: BufferRef, prefix: String) -> R<String> {
    Ok(state.client.resolve_msgid(&buf(&buffer)?, &prefix).await?.to_hex())
}

/// Every command, for `tauri::Builder::invoke_handler`.
#[macro_export]
macro_rules! bridge_handlers {
    () => {
        tauri::generate_handler![
            $crate::bridge::app_info,
            $crate::bridge::parse_command,
            $crate::bridge::command_help,
            $crate::bridge::poll_now,
            $crate::bridge::servers,
            $crate::bridge::add_server,
            $crate::bridge::networks,
            $crate::bridge::create_network,
            $crate::bridge::create_invite,
            $crate::bridge::join_network,
            $crate::bridge::set_nick,
            $crate::bridge::set_op,
            $crate::bridge::list_channels,
            $crate::bridge::create_channel,
            $crate::bridge::join_channel,
            $crate::bridge::invite,
            $crate::bridge::part,
            $crate::bridge::set_topic,
            $crate::bridge::open_query,
            $crate::bridge::send,
            $crate::bridge::send_action,
            $crate::bridge::edit,
            $crate::bridge::react,
            $crate::bridge::buffers,
            $crate::bridge::mark_read,
            $crate::bridge::names,
            $crate::bridge::whois,
            $crate::bridge::history,
            $crate::bridge::thread,
            $crate::bridge::resolve_msgid,
        ]
    };
}
