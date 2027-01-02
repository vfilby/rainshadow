//! Method dispatch: `(method, JSON args, body bytes)` → a core call → JSON or bytes.
//!
//! Method names and argument names are the desktop bridge's (`bridge.rs`): snake_case
//! methods, camelCase arguments, DTOs from `rainshadow-dto`. Thin, like the bridge: no
//! business logic here. Unknown arguments are refused, so a typo on the Swift side fails
//! loudly instead of silently using a default.

use rainshadow_core::BufferId;
use rainshadow_dto::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zeroize::Zeroizing;

use crate::state::{R, State};

pub enum Out {
    Json(Value),
    Bytes(Vec<u8>),
    /// Bytes that hold a secret (the notify seeds as JSON, the raw biometric wrapping key):
    /// built by hand, never through a `serde_json::Value`, and wiped once handed to the app.
    Secret(Zeroizing<Vec<u8>>),
}

fn ok<T: serde::Serialize>(v: T) -> R<Out> {
    serde_json::to_value(v).map(Out::Json).map_err(|e| ErrorDto::invalid(e.to_string()))
}

fn parse<T: DeserializeOwned>(args: &[u8]) -> R<T> {
    let args = if args.is_empty() { b"{}".as_slice() } else { args };
    serde_json::from_slice(args).map_err(|e| ErrorDto::invalid(format!("bad arguments: {e}")))
}

fn buf(b: &BufferRef) -> R<BufferId> {
    BufferId::try_from(b)
}

fn net(s: &str) -> R<rainshadow_core::NetworkId> {
    network_from_str(s)
}

/// Images shown inline are at most this big (the desktop's limit).
pub const PREVIEW_MAX: u64 = 16 * 1024 * 1024;

/// Declares the argument struct for one method and parses `args` into it.
macro_rules! args {
    ($args:expr, { $($f:ident : $t:ty),* $(,)? }) => {{
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        #[allow(dead_code, non_snake_case)]
        struct A { $($f: $t),* }
        parse::<A>($args)?
    }};
}

/// The call's body as a 32-byte key (Android's biometric wrapping key, raw); `None` for an
/// empty body (iOS: the core reads the Keychain). Wiped when dropped.
fn key32(body: &[u8]) -> R<Option<Zeroizing<[u8; 32]>>> {
    if body.is_empty() {
        return Ok(None);
    }
    let k: [u8; 32] = body.try_into().map_err(|_| ErrorDto {
        kind: "biometric".into(),
        message: "biometric unlock key is malformed; use the passcode".into(),
    })?;
    Ok(Some(Zeroizing::new(k)))
}

/// A passcode sent as UTF-8 bytes. The apps send passcodes as the call's body, never in
/// the JSON arguments, so they can keep them out of immutable strings and wipe their
/// buffer; here the bytes become the string in place (no copy), wiped when dropped.
pub(crate) fn passcode(bytes: Vec<u8>) -> R<Zeroizing<String>> {
    String::from_utf8(bytes).map(Zeroizing::new).map_err(|e| {
        Zeroizing::new(e.into_bytes());
        ErrorDto::invalid("the passcode isn't valid text")
    })
}

/// The body of `change_passcode`: the old passcode, a 0 byte, the new one.
pub(crate) fn two_passcodes(body: &mut Zeroizing<Vec<u8>>) -> R<(Zeroizing<String>, Zeroizing<String>)> {
    let i = body
        .iter()
        .position(|b| *b == 0)
        .ok_or_else(|| ErrorDto::invalid("change_passcode: expected old ‖ 0 ‖ new"))?;
    let new = passcode(body[i + 1..].to_vec())?;
    // Truncating leaves the new passcode's bytes in the spare capacity; the String keeps
    // the buffer, and wipes all of it when it drops.
    body.truncate(i);
    let old = passcode(std::mem::take(&mut **body))?;
    Ok((old, new))
}

/// `body` holds secrets for these methods (a passcode, a wrapping key): refuse JSON
/// arguments, so nothing secret is ever sent the old way by mistake.
fn no_args(args: &[u8]) -> R<()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct NoArgs {}
    parse::<NoArgs>(args).map(|_| ())
}

pub async fn call(st: &State, method: &str, args: &[u8], mut body: Zeroizing<Vec<u8>>) -> R<Out> {
    match method {
        // ----- lifecycle and encryption at rest (SPEC §9.1) -----
        // Passcodes and wrapping keys come as the body (bytes), not as JSON arguments.
        "app_info" => ok(st.app_info().await),
        "setup" => {
            no_args(args)?;
            st.setup(passcode(std::mem::take(&mut *body))?).await?;
            ok(st.app_info().await)
        }
        "unlock" => {
            no_args(args)?;
            st.unlock(passcode(std::mem::take(&mut *body))?).await?;
            ok(st.app_info().await)
        }
        // No passcode: create or reopen a plaintext data dir (`app_info.encrypted` false).
        "open_plain" => {
            no_args(args)?;
            st.open_plain().await?;
            ok(st.app_info().await)
        }
        "unlock_biometric" => {
            // Android's app-held wrapping key, raw; empty on iOS (the core reads the Keychain).
            no_args(args)?;
            st.unlock_biometric(key32(&body)?).await?;
            ok(st.app_info().await)
        }
        // Android only: the app's biometric check (BiometricManager, strong class).
        "set_biometric_availability" => {
            let a = args!(args, { available: bool, reason: Option<String> });
            crate::keychain::set_host_availability(if a.available {
                Ok(())
            } else {
                Err(a.reason.unwrap_or_else(|| "biometric unlock isn't available on this device".into()))
            });
            ok(st.app_info().await)
        }
        // Android only: turn biometric unlock on; the app seals the returned key. The answer
        // is bytes, not JSON: the 32 raw key bytes, then `{"account":…}`. Kotlin gets it as a
        // `ByteArray` it can wipe; a JSON string would make an immutable `String` copy of the
        // key that lives until the garbage collector gets to it.
        "enable_biometric_key" => {
            let (account, kek) = st.enable_biometric_key().await?;
            let account = serde_json::to_string(&account).map_err(|e| ErrorDto::invalid(e.to_string()))?;
            // Exact capacity: a growing Vec frees its earlier buffers unwiped.
            let mut out = Zeroizing::new(Vec::with_capacity(32 + account.len() + 12));
            out.extend_from_slice(kek.as_slice());
            out.extend_from_slice(br#"{"account":"#);
            out.extend_from_slice(account.as_bytes());
            out.push(b'}');
            debug_assert_eq!(out.capacity(), 32 + account.len() + 12);
            Ok(Out::Secret(out))
        }
        "lock" => {
            if !st.lock().await {
                return Err(ErrorDto {
                    kind: "busy".into(),
                    message: "rainshadow is locked, but a call still held its data; quit the app to be sure".into(),
                });
            }
            ok(st.app_info().await)
        }
        "retry_startup" => {
            st.retry().await;
            ok(st.app_info().await)
        }
        "change_passcode" => {
            no_args(args)?;
            let (old, new) = two_passcodes(&mut body)?;
            st.change_passcode(old, new).await?;
            ok(st.app_info().await)
        }
        // Settings → "Set a passcode" on a plaintext dir / "Remove passcode" (needs it).
        "add_passcode" => {
            no_args(args)?;
            st.add_passcode(passcode(std::mem::take(&mut *body))?).await?;
            ok(st.app_info().await)
        }
        "remove_passcode" => {
            no_args(args)?;
            st.remove_passcode(passcode(std::mem::take(&mut *body))?).await?;
            ok(st.app_info().await)
        }
        "set_biometric" => {
            let a = args!(args, { enabled: bool });
            st.set_biometric(a.enabled).await?;
            ok(st.app_info().await)
        }
        "erase_all" => {
            no_args(args)?;
            st.erase_all(passcode(std::mem::take(&mut *body))?).await?;
            ok(st.app_info().await)
        }
        // Is there a newer release? (The Android app is sideloaded: nothing else tells it.)
        // Works while locked; asks GitHub only, nothing about the user goes with it.
        "check_update" => ok(rainshadow_core::update::check()
            .await
            .map_err(|e| ErrorDto { kind: "network".into(), message: e.to_string() })?),
        "set_poll_ms" => {
            let a = args!(args, { ms: u64 });
            ok(st.set_poll_ms(a.ms).await?)
        }

        // ----- commands (shared parser) -----
        "parse_command" => {
            let a = args!(args, { input: String });
            match rainshadow_commands::parse(&a.input) {
                Ok(c) => ok(c),
                Err(m) => Err(ErrorDto { kind: if m.is_empty() { "empty" } else { "usage" }.into(), message: m }),
            }
        }
        "command_help" => ok(rainshadow_commands::HELP.iter().map(|(n, u)| (n.to_string(), u.to_string())).collect::<Vec<_>>()),
        "clean_link" => {
            let a = args!(args, { link: String });
            ok(rainshadow_commands::clean_link(&a.link))
        }
        "poll_now" => {
            st.client().await?.poll_once().await?;
            ok(())
        }

        // ----- servers and networks -----
        "servers" => ok(st.client().await?.servers().await.iter().map(ServerDto::from).collect::<Vec<_>>()),
        "networks" => ok(st.client().await?.networks().await.iter().map(NetworkDto::from).collect::<Vec<_>>()),
        "create_network" => {
            let a = args!(args, { link: String, name: String, nick: String });
            let link = rainshadow_commands::clean_link(&a.link);
            let id = st.client().await?.create_network(&link, a.name.trim(), a.nick.trim()).await?;
            ok(network_to_str(&id))
        }
        "create_invite" => {
            let a = args!(args, { network: String, note: Option<String> });
            ok(st.client().await?.create_invite_with_note(net(&a.network)?, a.note.as_deref()).await?)
        }
        // ----- several devices per person (SPEC §3.2) -----
        "create_device_link" => {
            let a = args!(args, { network: String });
            ok(st.client().await?.create_device_link(net(&a.network)?).await?)
        }
        "add_device" => {
            let a = args!(args, { link: String });
            let link = rainshadow_commands::clean_link(&a.link);
            st.client().await?.add_device(&link).await?;
            ok(())
        }
        // On the linking device: the code the new device shows (SPEC §3.2). Returns the network.
        "confirm_device_link" => {
            let a = args!(args, { code: String });
            ok(network_to_str(&st.client().await?.confirm_device_link(&a.code).await?))
        }
        "device_link_requests" => ok(st
            .client()
            .await?
            .device_link_requests()
            .await
            .iter()
            .map(DeviceLinkRequestDto::from)
            .collect::<Vec<_>>()),
        "devices" => {
            let a = args!(args, { network: String });
            ok(st.client().await?.devices(net(&a.network)?).await?.iter().map(DeviceDto::from).collect::<Vec<_>>())
        }
        "remove_device" => {
            let a = args!(args, { network: String, fingerprint: String, recovery_key: Option<String> });
            let key = a.recovery_key.map(Zeroizing::new);
            st.client()
                .await?
                .remove_device(net(&a.network)?, &a.fingerprint, key.as_deref().map(|k| k.as_str()))
                .await?;
            ok(())
        }
        // ----- account recovery (SPEC §3.3) -----
        "recovery_status" => ok(RecoveryStatusDto::from(&st.client().await?.recovery_status().await)),
        "skip_recovery" => {
            st.client().await?.skip_recovery().await;
            ok(())
        }
        // The key is returned as bytes, not JSON (see `enable_biometric_key`): the app shows
        // it once and wipes its copy.
        "recovery_setup" => {
            let key = Zeroizing::new(st.client().await?.recovery_setup().await?);
            Ok(Out::Secret(Zeroizing::new(key.as_bytes().to_vec())))
        }
        "recovery_rotate" => {
            let a = args!(args, { old_key: String });
            let old = Zeroizing::new(a.old_key);
            let key = Zeroizing::new(st.client().await?.recovery_rotate(&old).await?);
            Ok(Out::Secret(Zeroizing::new(key.as_bytes().to_vec())))
        }
        "set_recovery_gating" => {
            let a = args!(args, { on: bool, recovery_key: Option<String> });
            let key = a.recovery_key.map(Zeroizing::new);
            st.client().await?.set_recovery_gating(a.on, key.as_deref().map(|k| k.as_str())).await?;
            ok(())
        }
        "create_recovery_link" => {
            let a = args!(args, { network: String, nick: String });
            ok(st.client().await?.create_recovery_link(net(&a.network)?, a.nick.trim()).await?)
        }
        "recover_network" => {
            let a = args!(args, { link: String, nick: String, recovery_key: Option<String> });
            let link = rainshadow_commands::clean_link(&a.link);
            let key = a.recovery_key.map(Zeroizing::new);
            st.client()
                .await?
                .recover_network(&link, key.as_deref().map(|k| k.as_str()), a.nick.trim())
                .await?;
            ok(())
        }
        "forget_recovery_key" => {
            st.client().await?.forget_recovery_key().await;
            ok(())
        }
        "set_device_name" => {
            let a = args!(args, { name: String });
            st.client().await?.set_device_name(&a.name).await?;
            ok(())
        }
        "request_history" => {
            // `buffer`: where it was typed, so how it goes is said there (newer apps).
            let a = args!(args, { network: String, days: u64, buffer: Option<BufferRef> });
            match a.buffer {
                Some(b) => st.client().await?.request_history_in(&buf(&b)?, a.days).await?,
                None => st.client().await?.request_history(net(&a.network)?, a.days).await?,
            }
            ok(())
        }
        "history_transfers" => {
            ok(st.client().await?.history_transfers().await.iter().map(HistoryTransferDto::from).collect::<Vec<_>>())
        }
        "join_network" => {
            let a = args!(args, { link: String, nick: String });
            let link = rainshadow_commands::clean_link(&a.link);
            st.client().await?.join_network(&link, a.nick.trim()).await?;
            ok(())
        }
        "leave_network" => {
            let a = args!(args, { network: String, recovery_key: Option<String> });
            let key = a.recovery_key.map(Zeroizing::new);
            st.client()
                .await?
                .leave_network(net(&a.network)?, key.as_deref().map(|k| k.as_str()))
                .await?;
            ok(())
        }
        "pending_joins" => ok(st.client().await?.pending_joins().await.iter().map(PendingJoinDto::from).collect::<Vec<_>>()),
        "cancel_join" => {
            let a = args!(args, { id: String });
            st.client().await?.cancel_join(&a.id).await?;
            ok(())
        }
        "invites" => {
            let a = args!(args, { network: String });
            ok(st.client().await?.invites(net(&a.network)?).await?.iter().map(InviteDto::from).collect::<Vec<_>>())
        }
        "revoke_invite" => {
            let a = args!(args, { network: String, id: String });
            st.client().await?.revoke_invite(net(&a.network)?, &a.id).await?;
            ok(())
        }
        "kick_from_network" => {
            let a = args!(args, { network: String, nick: String, reason: Option<String> });
            st.client().await?.kick_from_network(net(&a.network)?, &a.nick, a.reason.as_deref()).await?;
            ok(())
        }
        "set_nick" => {
            let a = args!(args, { network: String, nick: String });
            st.client().await?.set_nick(net(&a.network)?, a.nick.trim()).await?;
            ok(())
        }
        // ----- avatars (SPEC §8.14): the picture travels as the call's body -----
        "set_avatar" => {
            no_args(args)?;
            st.client().await?.set_avatar(Some(std::mem::take(&mut *body))).await?;
            ok(())
        }
        "clear_avatar" => {
            st.client().await?.set_avatar(None).await?;
            ok(())
        }
        "my_avatar" => ok(st.client().await?.my_avatar().await),
        "avatar_image" => {
            let a = args!(args, { id: String });
            Ok(Out::Bytes(st.client().await?.avatar_image(&a.id).await?))
        }
        "set_op" => {
            let a = args!(args, { network: String, nick: String, grant: bool });
            st.client().await?.set_op(net(&a.network)?, &a.nick, a.grant).await?;
            ok(())
        }

        // ----- channels and queries -----
        "list_channels" => {
            let a = args!(args, { network: String });
            ok(st.client().await?.list_channels(net(&a.network)?).await?.iter().map(ChannelDto::from).collect::<Vec<_>>())
        }
        "create_channel" => {
            let a = args!(args, { network: String, name: String, closed: bool });
            ok(BufferRef::from(&st.client().await?.create_channel(net(&a.network)?, &a.name, a.closed).await?))
        }
        "join_channel" => {
            let a = args!(args, { network: String, name: String });
            ok(BufferRef::from(&st.client().await?.join_channel(net(&a.network)?, &a.name).await?))
        }
        "resolve_channel" => {
            let a = args!(args, { network: String, input: String });
            ok(BufferRef::from(&st.client().await?.resolve_channel(net(&a.network)?, &a.input).await?))
        }
        "invite" => {
            let a = args!(args, { channel: BufferRef, nick: String });
            st.client().await?.invite(&buf(&a.channel)?, &a.nick).await?;
            ok(())
        }
        "kick" => {
            let a = args!(args, { channel: BufferRef, nick: String, reason: Option<String> });
            st.client().await?.kick(&buf(&a.channel)?, &a.nick, a.reason.as_deref()).await?;
            ok(())
        }
        "part" => {
            let a = args!(args, { buffer: BufferRef, reason: Option<String> });
            st.client().await?.part(&buf(&a.buffer)?, a.reason.as_deref()).await?;
            ok(())
        }
        "set_topic" => {
            let a = args!(args, { channel: BufferRef, topic: String });
            st.client().await?.set_topic(&buf(&a.channel)?, &a.topic).await?;
            ok(())
        }
        "rename_channel" => {
            let a = args!(args, { channel: BufferRef, newName: String });
            ok(BufferRef::from(&st.client().await?.rename_channel(&buf(&a.channel)?, &a.newName).await?))
        }
        "set_channel_invite_only" => {
            let a = args!(args, { channel: BufferRef, inviteOnly: bool });
            st.client().await?.set_channel_invite_only(&buf(&a.channel)?, a.inviteOnly).await?;
            ok(())
        }
        "set_channel_group" => {
            let a = args!(args, { channel: BufferRef, group: Option<String> });
            st.client().await?.set_channel_group(&buf(&a.channel)?, a.group.as_deref()).await?;
            ok(())
        }
        // My sidebar layout (SPEC §8.10): private, synced to my other devices.
        "move_channel" => {
            let a = args!(args, { channel: BufferRef, section: String, before: Option<BufferRef> });
            let before = a.before.as_ref().map(buf).transpose()?;
            st.client().await?.move_channel(&buf(&a.channel)?, &a.section, before.as_ref()).await?;
            ok(())
        }
        "step_channel" => {
            let a = args!(args, { channel: BufferRef, up: bool });
            st.client().await?.step_channel(&buf(&a.channel)?, a.up).await?;
            ok(())
        }
        "move_section" => {
            let a = args!(args, { network: String, name: String, before: Option<String> });
            st.client().await?.move_section(net(&a.network)?, &a.name, a.before.as_deref()).await?;
            ok(())
        }
        "step_section" => {
            let a = args!(args, { network: String, name: String, up: bool });
            st.client().await?.step_section(net(&a.network)?, &a.name, a.up).await?;
            ok(())
        }
        "rename_section" => {
            let a = args!(args, { network: String, from: String, to: String });
            st.client().await?.rename_section(net(&a.network)?, &a.from, &a.to).await?;
            ok(())
        }
        "reset_layout" => {
            let a = args!(args, { network: String });
            st.client().await?.reset_layout(net(&a.network)?).await?;
            ok(())
        }
        "move_network" => {
            let a = args!(args, { network: String, before: Option<String> });
            let before = a.before.as_deref().map(net).transpose()?;
            st.client().await?.move_network(net(&a.network)?, before).await?;
            ok(())
        }
        "step_network" => {
            let a = args!(args, { network: String, up: bool });
            st.client().await?.step_network(net(&a.network)?, a.up).await?;
            ok(())
        }
        "open_query" => {
            let a = args!(args, { network: String, nick: String });
            ok(BufferRef::from(&st.client().await?.open_query(net(&a.network)?, &a.nick).await?))
        }

        // ----- messages -----
        "send" | "send_action" => {
            let a = args!(args, { buffer: BufferRef, text: String, replyTo: Option<String> });
            let reply_to = a.replyTo.as_deref().map(msgid_from_str).transpose()?;
            let c = st.client().await?;
            let b = buf(&a.buffer)?;
            let id = if method == "send" {
                c.send(&b, &a.text, reply_to).await?
            } else {
                c.send_action(&b, &a.text, reply_to).await?
            };
            ok(id.to_hex())
        }
        "edit" => {
            let a = args!(args, { buffer: BufferRef, target: String, text: String });
            st.client().await?.edit(&buf(&a.buffer)?, msgid_from_str(&a.target)?, &a.text).await?;
            ok(())
        }
        "react" => {
            let a = args!(args, { buffer: BufferRef, target: String, emoji: String, remove: bool });
            st.client().await?.react(&buf(&a.buffer)?, msgid_from_str(&a.target)?, &a.emoji, a.remove).await?;
            ok(())
        }

        // ----- files (SPEC §8.8): bytes travel as the call's body, never as a path -----
        "send_file" => {
            let a = args!(args, { buffer: BufferRef, name: String, caption: String, replyTo: Option<String> });
            let reply_to = a.replyTo.as_deref().map(msgid_from_str).transpose()?;
            let id = st.client().await?.send_file_bytes(&buf(&a.buffer)?, &a.name, std::mem::take(&mut *body), &a.caption, reply_to).await?;
            ok(id.to_hex())
        }
        "file_preview" => {
            let a = args!(args, { buffer: BufferRef, id: String });
            let (b, id) = (buf(&a.buffer)?, msgid_from_str(&a.id)?);
            let c = st.client().await?;
            let not_image = || ErrorDto { kind: "not_image".into(), message: "not an image that can be shown inline".into() };
            if c.file_info(&b, id).await?.size > PREVIEW_MAX {
                return Err(not_image());
            }
            let bytes = c.fetch_file(&b, id).await?;
            if rainshadow_core::files::sniff_image(&bytes).is_none() {
                return Err(not_image());
            }
            Ok(Out::Bytes(bytes))
        }
        "fetch_file" => {
            let a = args!(args, { buffer: BufferRef, id: String });
            Ok(Out::Bytes(st.client().await?.fetch_file(&buf(&a.buffer)?, msgid_from_str(&a.id)?).await?))
        }

        // ----- local state -----
        "buffers" => ok(st.client().await?.buffers().await.iter().map(BufferDto::from).collect::<Vec<_>>()),
        "mark_read" => {
            let a = args!(args, { buffer: BufferRef });
            st.client().await?.mark_read(&buf(&a.buffer)?).await;
            ok(())
        }
        "mark_unread" => {
            let a = args!(args, { buffer: BufferRef, from: String });
            st.client().await?.mark_unread(&buf(&a.buffer)?, msgid_from_str(&a.from)?).await?;
            ok(())
        }
        "mark_all_read" => {
            let a = args!(args, { network: Option<String> });
            let n = a.network.as_deref().map(net).transpose()?;
            st.client().await?.mark_all_read(n).await;
            ok(())
        }
        "names" => {
            let a = args!(args, { buffer: BufferRef });
            ok(st.client().await?.names(&buf(&a.buffer)?).await?.iter().map(MemberDto::from).collect::<Vec<_>>())
        }
        "whois" => {
            let a = args!(args, { network: String, nick: String });
            ok(MemberDto::from(&st.client().await?.whois(net(&a.network)?, &a.nick).await?))
        }
        "history_before" => {
            let a = args!(args, { buffer: BufferRef, before: Option<u64>, limit: usize });
            ok(HistoryPageDto::from(&st.client().await?.history_before(&buf(&a.buffer)?, a.before, a.limit.min(500)).await?))
        }
        "search" => {
            let a = args!(args, { query: String, buffer: Option<BufferRef>, limit: usize });
            let b = a.buffer.as_ref().map(buf).transpose()?;
            ok(st.client().await?.search(&a.query, b.as_ref(), a.limit.min(500)).await?.iter().map(ChatLineDto::from).collect::<Vec<_>>())
        }
        "thread" => {
            let a = args!(args, { buffer: BufferRef, root: String });
            ok(st.client().await?.thread(&buf(&a.buffer)?, msgid_from_str(&a.root)?).await?.iter().map(ChatLineDto::from).collect::<Vec<_>>())
        }
        "mark_thread_read" => {
            let a = args!(args, { buffer: BufferRef, msg: String });
            st.client().await?.mark_thread_read(&buf(&a.buffer)?, msgid_from_str(&a.msg)?).await?;
            ok(())
        }
        "catch_up" => {
            let a = args!(args, { limit: usize });
            ok(CatchUpDto::from(&st.client().await?.catch_up(a.limit.min(200)).await))
        }
        // ----- notifications (SPEC §8.9) -----
        "set_push_relays" => {
            // Works while locked: the allowlist is applied when the core starts.
            let a = args!(args, { relays: Vec<String> });
            st.set_push_relays(a.relays);
            ok(())
        }
        "push_settings" => ok(crate::push::settings_out(st.client().await?.push_settings().await)),
        "set_push" => {
            let a = args!(args, { settings: Option<crate::push::PushIn> });
            let s = a.settings.map(|s| s.into_settings()).transpose()?;
            st.client().await?.set_push(s).await?;
            ok(())
        }
        "set_network_push" => {
            let a = args!(args, { network: String, push: Option<crate::push::NetworkPushIn> });
            let p = a.push.map(|p| p.into_push()).transpose()?;
            st.client().await?.set_network_push(crate::push::network(&a.network)?, p).await?;
            ok(())
        }
        // The one call that hands Swift secrets: the notify keys (each the published cap
        // and the notify seed), for the keychain group the Notification Service Extension
        // reads (see push.rs).
        "push_notify_keys" => {
            let keys = st.client().await?.push_notify_keys().await;
            // base64url of raw bytes needs no JSON escaping. Exact capacity, so a growing
            // String never frees earlier buffers unwiped: per entry `{"cap":"` (8) + the
            // cap's base64url + `","seed":"` (10) + 43 chars of seed + `"}` (2), commas
            // between, brackets around.
            let b64_len = |n: usize| n.div_ceil(3) * 4 - (3 - n % 3) % 3;
            let cap = 2
                + keys.iter().map(|k| 63 + b64_len(k.cap.len())).sum::<usize>()
                + keys.len().saturating_sub(1);
            let mut json = Zeroizing::new(String::with_capacity(cap));
            json.push('[');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    json.push(',');
                }
                json.push_str("{\"cap\":\"");
                json.push_str(&Zeroizing::new(rainshadow_proto::b64::encode(&k.cap)));
                json.push_str("\",\"seed\":\"");
                json.push_str(&Zeroizing::new(rainshadow_proto::b64::encode(&k.seed)));
                json.push_str("\"}");
            }
            json.push(']');
            debug_assert_eq!(json.capacity(), cap);
            debug_assert_eq!(json.len(), cap);
            Ok(Out::Secret(Zeroizing::new(json.as_bytes().to_vec())))
        }

        // Who may sign previews for each of my caps (SPEC §8.9, #16). Not secret; the app
        // stores it next to the notify keys for the extension.
        "push_rosters" => {
            let r = st.client().await?.push_rosters().await;
            ok(r.iter().map(crate::push::RosterOut::from).collect::<Vec<_>>())
        }

        "set_notify" => {
            let a = args!(args, { buffer: BufferRef, level: NotifyLevelDto });
            st.client().await?.set_notify(&buf(&a.buffer)?, a.level.into()).await?;
            ok(())
        }
        // `/notify block|unblock <nick>` (SPEC §8.9): who may wake this phone through a conversation.
        "set_wake_blocked" => {
            let a = args!(args, { buffer: BufferRef, nick: String, blocked: bool });
            st.client().await?.set_wake_blocked(&buf(&a.buffer)?, &a.nick, a.blocked).await?;
            ok(())
        }
        "mark_compared" => {
            let a = args!(args, { network: String, nick: String });
            ok(MemberDto::from(&st.client().await?.mark_compared(net(&a.network)?, &a.nick).await?))
        }
        "unmark_compared" => {
            let a = args!(args, { network: String, nick: String });
            st.client().await?.unmark_compared(net(&a.network)?, &a.nick).await?;
            ok(())
        }
        "message_path" => {
            let a = args!(args, { buffer: BufferRef, id: String });
            ok(MessagePathDto::from(&st.client().await?.message_path(&buf(&a.buffer)?, msgid_from_str(&a.id)?).await?))
        }

        // ----- offline handling -----
        "outbox" => ok(st.client().await?.outbox().await.iter().map(PendingDto::from).collect::<Vec<_>>()),
        "connectivity" => ok(st.client().await?.connectivity().await.iter().map(ConnectivityDto::from).collect::<Vec<_>>()),
        "retry_now" => {
            st.client().await?.retry_now().await;
            ok(())
        }
        "discard_pending" => {
            let a = args!(args, { id: String });
            st.client().await?.discard_pending(msgid_from_str(&a.id)?).await?;
            ok(())
        }
        "retry_pending" => {
            let a = args!(args, { id: String });
            st.client().await?.retry_pending(msgid_from_str(&a.id)?).await?;
            ok(())
        }

        // ----- dev mode (SPEC §10.1): IDs, epochs, fingerprints; never a secret -----
        "dev_info" => {
            let a = args!(args, { network: String });
            ok(DevNetworkDto::from(&st.client().await?.dev_info(net(&a.network)?).await?))
        }

        _ => Err(ErrorDto { kind: "invalid".into(), message: format!("unknown method {method:?}") }),
    }
}
