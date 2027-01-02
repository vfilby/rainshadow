//! The UI's view of the client engine. `rainshadow_core::Client` implements it for real use;
//! [`crate::fake::FakeBackend`] implements it with canned data for `--fake` and tests.

use async_trait::async_trait;
use rainshadow_core::{
    BufferId, BufferInfo, CatchUp, ChannelInfo, ChatLine, Client, DevNetworkInfo, DeviceInfo, RecoveryStatus, Event, HistoryPage,
    HookInfo, InviteInfo, KeyStatus, Member, MessagePath, MsgId, NetworkId, NetworkInfo, NotifyLevel, PendingInfo,
    PendingJoinInfo, Result, ServerConnectivity, ServerEntry, ThreadSummary,
};
use tokio::sync::broadcast;

#[async_trait]
pub trait Backend: Send + Sync {
    fn subscribe(&self) -> broadcast::Receiver<Event>;
    fn start(&self);
    async fn poll_once(&self) -> Result<Vec<Event>>;
    async fn shutdown(&self) -> Result<()>;

    /// Servers in use; they come with creation and invite links.
    async fn servers(&self) -> Vec<ServerEntry>;
    /// The same server at a new URL (SPEC §6.7); returns how many networks moved. `force`
    /// lets the key check fall back to showing the keys to a server too old for the hash probe.
    async fn move_server(&self, from: &str, to: &str, force: bool) -> Result<usize>;

    /// Redeem a creation link from a server's owner (SPEC §7.1).
    async fn create_network(&self, creation_link: &str, name: &str, nick: &str) -> Result<NetworkId>;
    async fn create_invite(&self, network: NetworkId) -> Result<String>;
    /// Remove someone from the whole network (ops, SPEC §7.5).
    async fn kick_from_network(&self, network: NetworkId, nick: &str, reason: Option<&str>) -> Result<()>;
    /// Dev mode (SPEC §10.1): the network's IDs, generation, epochs and mailboxes.
    async fn dev_info(&self, network: NetworkId) -> Result<DevNetworkInfo>;
    /// Dev mode: ask the server whether the network's write key is still good.
    async fn dev_check_key(&self, network: NetworkId) -> Result<KeyStatus>;
    async fn join_network(&self, link: &str, nick: &str) -> Result<()>;
    async fn networks(&self) -> Vec<NetworkInfo>;
    async fn set_nick(&self, network: NetworkId, nick: &str) -> Result<()>;
    /// My picture on every network (SPEC §8.14): a picture file's bytes, or `None`.
    async fn set_avatar(&self, image: Option<Vec<u8>>) -> Result<()>;
    async fn set_op(&self, network: NetworkId, nick: &str, grant: bool) -> Result<()>;

    async fn list_channels(&self, network: NetworkId) -> Result<Vec<ChannelInfo>>;
    async fn create_channel(&self, network: NetworkId, name: &str, closed: bool)
    -> Result<BufferId>;
    async fn join_channel(&self, network: NetworkId, name: &str) -> Result<BufferId>;
    /// Typed `#name` / `#name~tag` → one of my channels (SPEC §8.2a).
    async fn resolve_channel(&self, network: NetworkId, input: &str) -> Result<BufferId>;
    async fn invite(&self, channel: &BufferId, nick: &str) -> Result<()>;
    async fn part(&self, buffer: &BufferId, reason: Option<&str>) -> Result<()>;
    async fn set_topic(&self, channel: &BufferId, topic: &str) -> Result<()>;
    /// Rename a listed channel (creator or op): same buffer, its title changes (`Event::BufferRenamed`).
    async fn rename_channel(&self, channel: &BufferId, new_name: &str) -> Result<BufferId>;
    async fn set_channel_invite_only(&self, channel: &BufferId, invite_only: bool) -> Result<()>;
    /// `None` = no group.
    async fn set_channel_group(&self, channel: &BufferId, group: Option<&str>) -> Result<()>;
    /// My own sidebar layout (SPEC §8.10): private, synced to my other devices.
    async fn move_channel(&self, channel: &BufferId, section: &str, before: Option<&BufferId>) -> Result<()>;
    async fn step_channel(&self, channel: &BufferId, up: bool) -> Result<()>;
    async fn step_section(&self, net: NetworkId, name: &str, up: bool) -> Result<()>;
    async fn rename_section(&self, net: NetworkId, from: &str, to: &str) -> Result<()>;
    async fn reset_layout(&self, net: NetworkId) -> Result<()>;
    async fn step_network(&self, net: NetworkId, up: bool) -> Result<()>;
    async fn open_query(&self, network: NetworkId, nick: &str) -> Result<BufferId>;

    async fn send(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>) -> Result<MsgId>;
    async fn send_action(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>)
    -> Result<MsgId>;
    async fn edit(&self, buffer: &BufferId, target: MsgId, text: &str) -> Result<()>;
    async fn react(&self, buffer: &BufferId, target: MsgId, emoji: &str, remove: bool)
    -> Result<()>;
    /// Share a file (upload, then the message). Slow for big files: run it in a task.
    async fn send_file(&self, buffer: &BufferId, path: &std::path::Path, caption: &str, reply_to: Option<MsgId>)
    -> Result<MsgId>;
    /// Save the file on a line to `dest` (a directory: under its own name, never overwriting).
    async fn save_file(&self, buffer: &BufferId, id: MsgId, dest: &std::path::Path) -> Result<std::path::PathBuf>;

    /// The TUI's saved note (its last open buffer), kept by the client as a private file so
    /// it is encrypted and rollback-counted with the rest (#28). `None` = nothing saved.
    async fn ui_state(&self) -> Option<Vec<u8>>;
    async fn set_ui_state(&self, bytes: &[u8]) -> Result<()>;

    async fn buffers(&self) -> Vec<BufferInfo>;
    /// The user is looking at `buffer`: reset its unread counter.
    async fn mark_read(&self, buffer: &BufferId);
    async fn names(&self, buffer: &BufferId) -> Result<Vec<Member>>;
    async fn whois(&self, network: NetworkId, nick: &str) -> Result<Member>;
    async fn thread(&self, buffer: &BufferId, root: MsgId) -> Result<Vec<ChatLine>>;
    async fn resolve_msgid(&self, buffer: &BufferId, hex_prefix: &str) -> Result<MsgId>;

    /// Up to `limit` lines older than `before` (a `ChatLine::seq`); `None` = newest page.
    async fn history_before(&self, buffer: &BufferId, before: Option<u64>, limit: usize)
    -> Result<HistoryPage>;
    /// Case-insensitive search of local history; newest match first.
    async fn search(&self, query: &str, buffer: Option<&BufferId>, limit: usize) -> Result<Vec<ChatLine>>;
    async fn leave_network(&self, network: NetworkId, recovery_key: Option<&str>) -> Result<()>;
    async fn kick(&self, channel: &BufferId, nick: &str, reason: Option<&str>) -> Result<()>;
    async fn pending_joins(&self) -> Vec<PendingJoinInfo>;
    async fn cancel_join(&self, id: &str) -> Result<()>;
    async fn invites(&self, network: NetworkId) -> Result<Vec<InviteInfo>>;
    async fn revoke_invite(&self, network: NetworkId, id: &str) -> Result<()>;
    async fn mark_unread(&self, buffer: &BufferId, from: MsgId) -> Result<()>;

    /// Messages queued while their server is unreachable, oldest first.
    async fn outbox(&self) -> Vec<PendingInfo>;
    /// Probe offline servers now and flush the outbox if they answer (results as events).
    async fn retry_now(&self);
    /// Drop a queued or failed message for good: its line is removed
    /// (`Event::LineRemoved`, plus `LineUpdated` for parents whose reply count changed).
    async fn discard_pending(&self, id: MsgId) -> Result<()>;
    /// Put a failed message back in the outbox: same id, same place in history; it turns
    /// Pending and goes out as soon as its server answers.
    async fn retry_pending(&self, id: MsgId) -> Result<()>;
    /// Per-server reachability, so the offline banner is right from the first frame.
    async fn connectivity(&self) -> Vec<ServerConnectivity>;
    // ----- phase R (REDESIGN §11): local only, nothing is sent -----

    /// C14: what's new everywhere, and every line that needs me with its reason.
    async fn catch_up(&self, limit: usize) -> CatchUp;
    /// C14 `/done [network]`.
    async fn mark_all_read(&self, network: Option<NetworkId>);
    /// C15 `/follow`, `/unfollow`.
    async fn follow_thread(&self, buffer: &BufferId, msg: MsgId, follow: bool) -> Result<ThreadSummary>;
    /// C15: I've seen this thread's replies.
    async fn mark_thread_read(&self, buffer: &BufferId, msg: MsgId) -> Result<()>;
    /// C15: the threads in a buffer.
    async fn thread_summaries(&self, buffer: &BufferId) -> Result<Vec<ThreadSummary>>;
    /// C15: threads I follow, everywhere.
    async fn followed_threads(&self) -> Vec<ThreadSummary>;
    /// C17 `/notify all|you|quiet`.
    async fn set_notify(&self, buffer: &BufferId, level: NotifyLevel) -> Result<()>;
    /// `/notify block|unblock <nick>` (SPEC §8.9).
    async fn set_wake_blocked(&self, buffer: &BufferId, nick: &str, blocked: bool) -> Result<()>;
    /// `/hook add <name>` (SPEC §8.12): returns the hook link.
    async fn hook_add(&self, buffer: &BufferId, name: &str) -> Result<String>;
    /// `/hook list`.
    async fn hooks(&self, buffer: &BufferId) -> Result<Vec<HookInfo>>;
    /// `/hook link <name>`.
    async fn hook_link(&self, buffer: &BufferId, name: &str) -> Result<String>;
    /// `/hook remove <name>`.
    async fn hook_remove(&self, buffer: &BufferId, name: &str) -> Result<()>;
    /// C17 `/highlight add|del <word>`: returns the list.
    async fn set_highlight(&self, network: NetworkId, word: &str, add: bool) -> Result<Vec<String>>;
    /// C17 `/highlight list`.
    async fn highlights(&self, network: NetworkId) -> Result<Vec<String>>;
    /// C18 `/verify <nick>`.
    async fn mark_compared(&self, network: NetworkId, nick: &str) -> Result<Member>;
    /// C18 `/unverify <nick>`.
    async fn unmark_compared(&self, network: NetworkId, nick: &str) -> Result<()>;
    /// C20 `/network invite [note]`.
    async fn create_invite_with_note(&self, network: NetworkId, note: Option<&str>) -> Result<String>;
    /// C21 `/why <msgid>`.
    async fn message_path(&self, buffer: &BufferId, id: MsgId) -> Result<MessagePath>;

    /// `/fake offline|online`: simulate the server going away. False = not supported.
    fn simulate_offline(&self, _offline: bool) -> bool {
        false
    }

    // ----- several devices per person (SPEC §3.2); the fake backend has none -----
    async fn create_device_link(&self, _network: NetworkId) -> Result<String> {
        Err(no_devices())
    }
    async fn add_device(&self, _link: &str) -> Result<()> {
        Err(no_devices())
    }
    async fn confirm_device_link(&self, _code: &str) -> Result<NetworkId> {
        Err(no_devices())
    }
    async fn devices(&self, _network: NetworkId) -> Result<Vec<DeviceInfo>> {
        Err(no_devices())
    }
    async fn remove_device(&self, _network: NetworkId, _fingerprint: &str, _recovery_key: Option<&str>) -> Result<()> {
        Err(no_devices())
    }
    async fn set_device_name(&self, _name: &str) -> Result<()> {
        Err(no_devices())
    }

    // ----- account recovery (SPEC §3.3); the fake backend has none -----
    async fn recovery_status(&self) -> Result<RecoveryStatus> {
        Err(no_devices())
    }
    async fn recovery_setup(&self) -> Result<String> {
        Err(no_devices())
    }
    async fn recovery_rotate(&self, _old_key: &str) -> Result<String> {
        Err(no_devices())
    }
    async fn set_recovery_gating(&self, _on: bool, _recovery_key: Option<&str>) -> Result<()> {
        Err(no_devices())
    }
    async fn create_recovery_link(&self, _network: NetworkId, _nick: &str) -> Result<String> {
        Err(no_devices())
    }
    async fn recover_network(&self, _link: &str, _recovery_key: Option<&str>, _nick: &str) -> Result<()> {
        Err(no_devices())
    }
    async fn forget_recovery_key(&self) {}
    async fn skip_recovery(&self) {}
    async fn request_history(&self, _buffer: &BufferId, _days: u64) -> Result<()> {
        Err(no_devices())
    }
}

fn no_devices() -> rainshadow_core::ClientError {
    rainshadow_core::ClientError::Invalid("devices aren't available in this mode".into())
}

#[async_trait]
impl Backend for Client {
    fn subscribe(&self) -> broadcast::Receiver<Event> {
        Client::subscribe(self)
    }
    fn start(&self) {
        Client::start(self)
    }
    async fn poll_once(&self) -> Result<Vec<Event>> {
        Client::poll_once(self).await
    }
    async fn shutdown(&self) -> Result<()> {
        Client::shutdown(self).await
    }
    async fn servers(&self) -> Vec<ServerEntry> {
        Client::servers(self).await
    }
    async fn move_server(&self, from: &str, to: &str, force: bool) -> Result<usize> {
        Client::move_server(self, from, to, force).await
    }
    async fn create_network(&self, creation_link: &str, name: &str, nick: &str) -> Result<NetworkId> {
        Client::create_network(self, creation_link, name, nick).await
    }
    async fn create_invite(&self, network: NetworkId) -> Result<String> {
        Client::create_invite(self, network).await
    }
    async fn kick_from_network(&self, network: NetworkId, nick: &str, reason: Option<&str>) -> Result<()> {
        Client::kick_from_network(self, network, nick, reason).await
    }
    async fn dev_info(&self, network: NetworkId) -> Result<DevNetworkInfo> {
        Client::dev_info(self, network).await
    }
    async fn dev_check_key(&self, network: NetworkId) -> Result<KeyStatus> {
        Client::dev_check_key(self, network).await
    }
    async fn join_network(&self, link: &str, nick: &str) -> Result<()> {
        Client::join_network(self, link, nick).await
    }
    async fn networks(&self) -> Vec<NetworkInfo> {
        Client::networks(self).await
    }
    async fn set_nick(&self, network: NetworkId, nick: &str) -> Result<()> {
        Client::set_nick(self, network, nick).await
    }
    async fn set_avatar(&self, image: Option<Vec<u8>>) -> Result<()> {
        Client::set_avatar(self, image).await
    }
    async fn set_op(&self, network: NetworkId, nick: &str, grant: bool) -> Result<()> {
        Client::set_op(self, network, nick, grant).await
    }
    async fn list_channels(&self, network: NetworkId) -> Result<Vec<ChannelInfo>> {
        Client::list_channels(self, network).await
    }
    async fn create_channel(
        &self,
        network: NetworkId,
        name: &str,
        closed: bool,
    ) -> Result<BufferId> {
        Client::create_channel(self, network, name, closed).await
    }
    async fn join_channel(&self, network: NetworkId, name: &str) -> Result<BufferId> {
        Client::join_channel(self, network, name).await
    }
    async fn resolve_channel(&self, network: NetworkId, input: &str) -> Result<BufferId> {
        Client::resolve_channel(self, network, input).await
    }
    async fn invite(&self, channel: &BufferId, nick: &str) -> Result<()> {
        Client::invite(self, channel, nick).await
    }
    async fn part(&self, buffer: &BufferId, reason: Option<&str>) -> Result<()> {
        Client::part(self, buffer, reason).await
    }
    async fn set_topic(&self, channel: &BufferId, topic: &str) -> Result<()> {
        Client::set_topic(self, channel, topic).await
    }
    async fn rename_channel(&self, channel: &BufferId, new_name: &str) -> Result<BufferId> {
        Client::rename_channel(self, channel, new_name).await
    }
    async fn set_channel_invite_only(&self, channel: &BufferId, invite_only: bool) -> Result<()> {
        Client::set_channel_invite_only(self, channel, invite_only).await
    }
    async fn set_channel_group(&self, channel: &BufferId, group: Option<&str>) -> Result<()> {
        Client::set_channel_group(self, channel, group).await
    }
    async fn move_channel(&self, channel: &BufferId, section: &str, before: Option<&BufferId>) -> Result<()> {
        Client::move_channel(self, channel, section, before).await
    }
    async fn step_channel(&self, channel: &BufferId, up: bool) -> Result<()> {
        Client::step_channel(self, channel, up).await
    }
    async fn step_section(&self, net: NetworkId, name: &str, up: bool) -> Result<()> {
        Client::step_section(self, net, name, up).await
    }
    async fn rename_section(&self, net: NetworkId, from: &str, to: &str) -> Result<()> {
        Client::rename_section(self, net, from, to).await
    }
    async fn reset_layout(&self, net: NetworkId) -> Result<()> {
        Client::reset_layout(self, net).await
    }
    async fn step_network(&self, net: NetworkId, up: bool) -> Result<()> {
        Client::step_network(self, net, up).await
    }
    async fn open_query(&self, network: NetworkId, nick: &str) -> Result<BufferId> {
        Client::open_query(self, network, nick).await
    }
    async fn send(&self, buffer: &BufferId, text: &str, reply_to: Option<MsgId>) -> Result<MsgId> {
        Client::send(self, buffer, text, reply_to).await
    }
    async fn send_action(
        &self,
        buffer: &BufferId,
        text: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        Client::send_action(self, buffer, text, reply_to).await
    }
    async fn edit(&self, buffer: &BufferId, target: MsgId, text: &str) -> Result<()> {
        Client::edit(self, buffer, target, text).await
    }
    async fn react(
        &self,
        buffer: &BufferId,
        target: MsgId,
        emoji: &str,
        remove: bool,
    ) -> Result<()> {
        Client::react(self, buffer, target, emoji, remove).await
    }
    async fn send_file(
        &self,
        buffer: &BufferId,
        path: &std::path::Path,
        caption: &str,
        reply_to: Option<MsgId>,
    ) -> Result<MsgId> {
        Client::send_file(self, buffer, path, caption, reply_to).await
    }
    async fn save_file(&self, buffer: &BufferId, id: MsgId, dest: &std::path::Path) -> Result<std::path::PathBuf> {
        Client::save_file(self, buffer, id, dest).await
    }
    async fn ui_state(&self) -> Option<Vec<u8>> {
        // A rolled-back or unreadable note is forgotten, not fatal: it only names a buffer.
        Client::ui_state(self).await.ok().flatten()
    }
    async fn set_ui_state(&self, bytes: &[u8]) -> Result<()> {
        Client::set_ui_state(self, bytes).await
    }
    async fn buffers(&self) -> Vec<BufferInfo> {
        Client::buffers(self).await
    }
    async fn mark_read(&self, buffer: &BufferId) {
        Client::mark_read(self, buffer).await
    }
    async fn names(&self, buffer: &BufferId) -> Result<Vec<Member>> {
        Client::names(self, buffer).await
    }
    async fn whois(&self, network: NetworkId, nick: &str) -> Result<Member> {
        Client::whois(self, network, nick).await
    }
    async fn thread(&self, buffer: &BufferId, root: MsgId) -> Result<Vec<ChatLine>> {
        Client::thread(self, buffer, root).await
    }
    async fn resolve_msgid(&self, buffer: &BufferId, hex_prefix: &str) -> Result<MsgId> {
        Client::resolve_msgid(self, buffer, hex_prefix).await
    }
    async fn history_before(
        &self,
        buffer: &BufferId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<HistoryPage> {
        Client::history_before(self, buffer, before, limit).await
    }
    async fn search(&self, query: &str, buffer: Option<&BufferId>, limit: usize) -> Result<Vec<ChatLine>> {
        Client::search(self, query, buffer, limit).await
    }
    async fn leave_network(&self, network: NetworkId, recovery_key: Option<&str>) -> Result<()> {
        Client::leave_network(self, network, recovery_key).await
    }
    async fn kick(&self, channel: &BufferId, nick: &str, reason: Option<&str>) -> Result<()> {
        Client::kick(self, channel, nick, reason).await
    }
    async fn pending_joins(&self) -> Vec<PendingJoinInfo> {
        Client::pending_joins(self).await
    }
    async fn cancel_join(&self, id: &str) -> Result<()> {
        Client::cancel_join(self, id).await
    }
    async fn invites(&self, network: NetworkId) -> Result<Vec<InviteInfo>> {
        Client::invites(self, network).await
    }
    async fn revoke_invite(&self, network: NetworkId, id: &str) -> Result<()> {
        Client::revoke_invite(self, network, id).await
    }
    async fn mark_unread(&self, buffer: &BufferId, from: MsgId) -> Result<()> {
        Client::mark_unread(self, buffer, from).await
    }
    async fn outbox(&self) -> Vec<PendingInfo> {
        Client::outbox(self).await
    }
    async fn retry_now(&self) {
        Client::retry_now(self).await
    }
    async fn discard_pending(&self, id: MsgId) -> Result<()> {
        Client::discard_pending(self, id).await
    }
    async fn retry_pending(&self, id: MsgId) -> Result<()> {
        Client::retry_pending(self, id).await
    }
    async fn connectivity(&self) -> Vec<ServerConnectivity> {
        Client::connectivity(self).await
    }
    async fn catch_up(&self, limit: usize) -> CatchUp {
        Client::catch_up(self, limit).await
    }
    async fn mark_all_read(&self, network: Option<NetworkId>) {
        Client::mark_all_read(self, network).await
    }
    async fn follow_thread(&self, buffer: &BufferId, msg: MsgId, follow: bool) -> Result<ThreadSummary> {
        if follow {
            Client::follow_thread(self, buffer, msg).await
        } else {
            Client::unfollow_thread(self, buffer, msg).await
        }
    }
    async fn mark_thread_read(&self, buffer: &BufferId, msg: MsgId) -> Result<()> {
        Client::mark_thread_read(self, buffer, msg).await
    }
    async fn thread_summaries(&self, buffer: &BufferId) -> Result<Vec<ThreadSummary>> {
        Client::thread_summaries(self, buffer).await
    }
    async fn followed_threads(&self) -> Vec<ThreadSummary> {
        Client::followed_threads(self).await
    }
    async fn set_notify(&self, buffer: &BufferId, level: NotifyLevel) -> Result<()> {
        Client::set_notify(self, buffer, level).await
    }
    async fn set_wake_blocked(&self, buffer: &BufferId, nick: &str, blocked: bool) -> Result<()> {
        Client::set_wake_blocked(self, buffer, nick, blocked).await.map(|_| ())
    }
    async fn hook_add(&self, buffer: &BufferId, name: &str) -> Result<String> {
        Client::hook_add(self, buffer, name).await
    }
    async fn hooks(&self, buffer: &BufferId) -> Result<Vec<HookInfo>> {
        Client::hooks(self, buffer).await
    }
    async fn hook_link(&self, buffer: &BufferId, name: &str) -> Result<String> {
        Client::hook_link(self, buffer, name).await
    }
    async fn hook_remove(&self, buffer: &BufferId, name: &str) -> Result<()> {
        Client::hook_remove(self, buffer, name).await
    }
    async fn set_highlight(&self, network: NetworkId, word: &str, add: bool) -> Result<Vec<String>> {
        if add {
            Client::add_highlight(self, network, word).await
        } else {
            Client::remove_highlight(self, network, word).await
        }
    }
    async fn highlights(&self, network: NetworkId) -> Result<Vec<String>> {
        Client::highlights(self, network).await
    }
    async fn mark_compared(&self, network: NetworkId, nick: &str) -> Result<Member> {
        Client::mark_compared(self, network, nick).await
    }
    async fn unmark_compared(&self, network: NetworkId, nick: &str) -> Result<()> {
        Client::unmark_compared(self, network, nick).await
    }
    async fn create_invite_with_note(&self, network: NetworkId, note: Option<&str>) -> Result<String> {
        Client::create_invite_with_note(self, network, note).await
    }
    async fn message_path(&self, buffer: &BufferId, id: MsgId) -> Result<MessagePath> {
        Client::message_path(self, buffer, id).await
    }
    async fn create_device_link(&self, network: NetworkId) -> Result<String> {
        Client::create_device_link(self, network).await
    }
    async fn add_device(&self, link: &str) -> Result<()> {
        Client::add_device(self, link).await
    }
    async fn confirm_device_link(&self, code: &str) -> Result<NetworkId> {
        Client::confirm_device_link(self, code).await
    }
    async fn devices(&self, network: NetworkId) -> Result<Vec<DeviceInfo>> {
        Client::devices(self, network).await
    }
    async fn remove_device(&self, network: NetworkId, fingerprint: &str, recovery_key: Option<&str>) -> Result<()> {
        Client::remove_device(self, network, fingerprint, recovery_key).await
    }
    async fn set_device_name(&self, name: &str) -> Result<()> {
        Client::set_device_name(self, name).await
    }
    async fn recovery_status(&self) -> Result<RecoveryStatus> {
        Ok(Client::recovery_status(self).await)
    }
    async fn recovery_setup(&self) -> Result<String> {
        Client::recovery_setup(self).await
    }
    async fn recovery_rotate(&self, old_key: &str) -> Result<String> {
        Client::recovery_rotate(self, old_key).await
    }
    async fn set_recovery_gating(&self, on: bool, recovery_key: Option<&str>) -> Result<()> {
        Client::set_recovery_gating(self, on, recovery_key).await
    }
    async fn create_recovery_link(&self, network: NetworkId, nick: &str) -> Result<String> {
        Client::create_recovery_link(self, network, nick).await
    }
    async fn recover_network(&self, link: &str, recovery_key: Option<&str>, nick: &str) -> Result<()> {
        Client::recover_network(self, link, recovery_key, nick).await
    }
    async fn forget_recovery_key(&self) {
        Client::forget_recovery_key(self).await
    }
    async fn skip_recovery(&self) {
        Client::skip_recovery(self).await
    }
    async fn request_history(&self, buffer: &BufferId, days: u64) -> Result<()> {
        Client::request_history_in(self, buffer, days).await
    }
}
