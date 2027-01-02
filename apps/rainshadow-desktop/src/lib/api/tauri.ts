// Backend over the Tauri bridge (src-tauri/src/bridge.rs). Thin: one invoke per method.
// Tauri maps camelCase JS argument names to the snake_case Rust parameters.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Backend, Unsubscribe } from "./backend";
import type {
  AppEventDto,
  AppInfoDto,
  BufferCatchUpDto,
  BufferDto,
  BufferRef,
  ChannelDto,
  CatchUpDto,
  ChatLineDto,
  ComparedMarkDto,
  Command,
  CommandEffectDto,
  ConnectivityDto,
  DevNetworkDto,
  DeviceDto,
  DeviceLinkRequestDto,
  HistoryTransferDto,
  EncryptionDto,
  EventDto,
  HistoryPageDto,
  HookDto,
  InviteDto,
  KeyStatusDto,
  MemberDto,
  MessagePathDto,
  NetworkDto,
  NotifyLevelDto,
  PendingDto,
  PendingJoinDto,
  RecoveryStatusDto,
  ServerDto,
  SettingsDto,
  ThreadSummaryDto,
  UpdateCheckDto,
} from "./bindings";

export const EVENT_CHANNEL = "rainshadow://event";
export const APP_CHANNEL = "rainshadow://app";

export class TauriBackend implements Backend {
  readonly kind = "tauri" as const;

  async onEvent(handler: (e: EventDto) => void): Promise<Unsubscribe> {
    return listen<EventDto>(EVENT_CHANNEL, (msg) => handler(msg.payload));
  }

  async onAppEvent(handler: (e: AppEventDto) => void): Promise<Unsubscribe> {
    return listen<AppEventDto>(APP_CHANNEL, (msg) => handler(msg.payload));
  }

  appInfo = () => invoke<AppInfoDto>("app_info");
  retryStartup = () => invoke<AppInfoDto>("retry_startup");
  revealDataDir = () => invoke<void>("reveal_data_dir");
  updateStatus = () => invoke<UpdateCheckDto | null>("update_status");
  checkForUpdates = () => invoke<UpdateCheckDto>("check_for_updates");
  openUpdate = () => invoke<void>("open_update");
  useDataDir = (path: string | null) => invoke<AppInfoDto>("use_data_dir", { path });
  unlock = (passcode: string) => invoke<AppInfoDto>("unlock", { passcode });
  unlockTouchId = () => invoke<AppInfoDto>("unlock_touch_id");
  setupEncryption = (passcode: string) => invoke<AppInfoDto>("setup_encryption", { passcode });
  skipEncryption = () => invoke<AppInfoDto>("skip_encryption");
  encryptionStatus = () => invoke<EncryptionDto>("encryption_status");
  enableEncryption = (passcode: string) => invoke<EncryptionDto>("enable_encryption", { passcode });
  changePasscode = (old: string, next: string) => invoke<EncryptionDto>("change_passcode", { old, new: next });
  disableEncryption = (passcode: string) => invoke<EncryptionDto>("disable_encryption", { passcode });
  setTouchId = (enabled: boolean) => invoke<EncryptionDto>("set_touch_id", { enabled });
  parseCommand = (input: string) => invoke<Command>("parse_command", { input });
  commandHelp = () => invoke<Array<[string, string]>>("command_help");
  commandEffect = (name: string, vars: Array<[string, string]>) => invoke<CommandEffectDto | null>("command_effect", { name, vars });
  pollNow = () => invoke<void>("poll_now");
  outbox = () => invoke<PendingDto[]>("outbox");
  connectivity = () => invoke<ConnectivityDto[]>("connectivity");
  retryNow = () => invoke<void>("retry_now");
  discardPending = (id: string) => invoke<void>("discard_pending", { id });
  retryPending = (id: string) => invoke<void>("retry_pending", { id });
  getSettings = () => invoke<SettingsDto>("get_settings");
  setSettings = (settings: SettingsDto) => invoke<SettingsDto>("set_settings", { settings });
  setViewState = (focusedBuffer: BufferRef | null) => invoke<void>("set_view_state", { focusedBuffer });

  servers = () => invoke<ServerDto[]>("servers");
  moveServer = (from: string, to: string, force: boolean) => invoke<number>("move_server", { from, to, force });

  networks = () => invoke<NetworkDto[]>("networks");
  createNetwork = (link: string, name: string, nick: string) =>
    invoke<string>("create_network", { link, name, nick });
  createInvite = (network: string) => invoke<string>("create_invite", { network });
  joinNetwork = (link: string, nick: string) => invoke<void>("join_network", { link, nick });
  createDeviceLink = (network: string) => invoke<string>("create_device_link", { network });
  addDevice = (link: string) => invoke<void>("add_device", { link });
  confirmDeviceLink = (code: string) => invoke<string>("confirm_device_link", { code });
  deviceLinkRequests = () => invoke<DeviceLinkRequestDto[]>("device_link_requests");
  skipRecovery = () => invoke<void>("skip_recovery");
  devices = (network: string) => invoke<DeviceDto[]>("devices", { network });
  removeDevice = (network: string, fingerprint: string, recoveryKey: string | null = null) =>
    invoke<void>("remove_device", { network, fingerprint, recoveryKey });
  recoveryStatus = () => invoke<RecoveryStatusDto>("recovery_status");
  recoverySetup = () => invoke<string>("recovery_setup");
  recoveryRotate = (oldKey: string) => invoke<string>("recovery_rotate", { oldKey });
  setRecoveryGating = (on: boolean, recoveryKey: string | null = null) => invoke<void>("set_recovery_gating", { on, recoveryKey });
  createRecoveryLink = (network: string, nick: string) => invoke<string>("create_recovery_link", { network, nick });
  recoverNetwork = (link: string, recoveryKey: string | null, nick: string) => invoke<void>("recover_network", { link, recoveryKey, nick });
  forgetRecoveryKey = () => invoke<void>("forget_recovery_key");
  setDeviceName = (name: string) => invoke<void>("set_device_name", { name });
  requestHistory = (buffer: BufferRef, days: number) => invoke<void>("request_history", { buffer, days });
  historyTransfers = () => invoke<HistoryTransferDto[]>("history_transfers");
  quit = () => invoke<void>("quit");
  leaveNetwork = (network: string, recoveryKey: string | null = null) => invoke<void>("leave_network", { network, recoveryKey });
  pendingJoins = () => invoke<PendingJoinDto[]>("pending_joins");
  cancelJoin = (id: string) => invoke<void>("cancel_join", { id });
  invites = (network: string) => invoke<InviteDto[]>("invites", { network });
  revokeInvite = (network: string, id: string) => invoke<void>("revoke_invite", { network, id });
  setNick = (network: string, nick: string) => invoke<void>("set_nick", { network, nick });
  // The picture travels as the raw IPC body (bridge.rs `set_avatar`), like `send_file`.
  setAvatar = (bytes: Uint8Array) => invoke<void>("set_avatar", bytes);
  clearAvatar = () => invoke<void>("clear_avatar");
  myAvatar = () => invoke<string | null>("my_avatar");
  avatarImage = (id: string) => invoke<ArrayBuffer>("avatar_image", { id });
  setOp = (network: string, nick: string, grant: boolean) =>
    invoke<void>("set_op", { network, nick, grant });
  kickFromNetwork = (network: string, nick: string, reason: string | null) =>
    invoke<void>("kick_from_network", { network, nick, reason });

  listChannels = (network: string) =>
    invoke<ChannelDto[]>("list_channels", { network });
  createChannel = (network: string, name: string, closed: boolean) =>
    invoke<BufferRef>("create_channel", { network, name, closed });
  joinChannel = (network: string, name: string) =>
    invoke<BufferRef>("join_channel", { network, name });
  resolveChannel = (network: string, input: string) =>
    invoke<BufferRef>("resolve_channel", { network, input });
  invite = (channel: BufferRef, nick: string) => invoke<void>("invite", { channel, nick });
  kick = (channel: BufferRef, nick: string, reason: string | null) =>
    invoke<void>("kick", { channel, nick, reason });
  part = (buffer: BufferRef, reason: string | null) => invoke<void>("part", { buffer, reason });
  setTopic = (channel: BufferRef, topic: string) => invoke<void>("set_topic", { channel, topic });
  hookAdd = (channel: BufferRef, name: string) => invoke<string>("hook_add", { channel, name });
  hooks = (channel: BufferRef) => invoke<HookDto[]>("hooks", { channel });
  hookLink = (channel: BufferRef, name: string) => invoke<string>("hook_link", { channel, name });
  hookRemove = (channel: BufferRef, name: string) => invoke<void>("hook_remove", { channel, name });
  renameChannel = (channel: BufferRef, newName: string) =>
    invoke<BufferRef>("rename_channel", { channel, newName });
  setChannelInviteOnly = (channel: BufferRef, inviteOnly: boolean) =>
    invoke<void>("set_channel_invite_only", { channel, inviteOnly });
  setChannelGroup = (channel: BufferRef, group: string | null) =>
    invoke<void>("set_channel_group", { channel, group });

  moveChannel = (channel: BufferRef, section: string, before: BufferRef | null) =>
    invoke<void>("move_channel", { channel, section, before });
  stepChannel = (channel: BufferRef, up: boolean) => invoke<void>("step_channel", { channel, up });
  moveSection = (network: string, name: string, before: string | null) =>
    invoke<void>("move_section", { network, name, before });
  stepSection = (network: string, name: string, up: boolean) => invoke<void>("step_section", { network, name, up });
  renameSection = (network: string, from: string, to: string) => invoke<void>("rename_section", { network, from, to });
  resetLayout = (network: string) => invoke<void>("reset_layout", { network });
  moveNetwork = (network: string, before: string | null) => invoke<void>("move_network", { network, before });
  stepNetwork = (network: string, up: boolean) => invoke<void>("step_network", { network, up });

  openQuery = (network: string, nick: string) => invoke<BufferRef>("open_query", { network, nick });

  send = (buffer: BufferRef, text: string, replyTo: string | null) =>
    invoke<string>("send", { buffer, text, replyTo });
  sendAction = (buffer: BufferRef, text: string, replyTo: string | null) =>
    invoke<string>("send_action", { buffer, text, replyTo });
  edit = (buffer: BufferRef, target: string, text: string) =>
    invoke<void>("edit", { buffer, target, text });
  react = (buffer: BufferRef, target: string, emoji: string, remove: boolean) =>
    invoke<void>("react", { buffer, target, emoji, remove });

  // The bytes travel as the raw IPC body; the rest as one percent-encoded JSON header
  // (bridge.rs `send_file`).
  sendFile = (buffer: BufferRef, name: string, bytes: Uint8Array, caption: string, replyTo: string | null) =>
    invoke<string>("send_file", bytes, {
      headers: { "x-rainshadow-file": encodeURIComponent(JSON.stringify({ buffer, name, caption, replyTo })) },
    });
  filePreview = (buffer: BufferRef, id: string) => invoke<ArrayBuffer>("file_preview", { buffer, id });
  saveFile = (buffer: BufferRef, id: string) => invoke<string>("save_file", { buffer, id });
  revealFile = (path: string) => invoke<void>("reveal_file", { path });
  fileMedia = (buffer: BufferRef, id: string) => invoke<ArrayBuffer>("file_media", { buffer, id });
  filePdf = (buffer: BufferRef, id: string) => invoke<ArrayBuffer>("file_pdf", { buffer, id });
  openFile = (path: string) => invoke<void>("open_file", { path });
  openLink = (url: string) => invoke<void>("open_link", { url });

  buffers = () => invoke<BufferDto[]>("buffers");
  markRead = (buffer: BufferRef) => invoke<void>("mark_read", { buffer });
  markUnread = (buffer: BufferRef, from: string) => invoke<void>("mark_unread", { buffer, from });
  names = (buffer: BufferRef) => invoke<MemberDto[]>("names", { buffer });
  whois = (network: string, nick: string) =>
    invoke<MemberDto>("whois", { network, nick });
  history = (buffer: BufferRef, limit: number) =>
    invoke<ChatLineDto[]>("history", { buffer, limit });
  historyBefore = (buffer: BufferRef, before: number | null, limit: number) =>
    invoke<HistoryPageDto>("history_before", { buffer, before, limit });
  search = (query: string, buffer: BufferRef | null, limit: number) =>
    invoke<ChatLineDto[]>("search", { query, buffer, limit });
  thread = (buffer: BufferRef, root: string) =>
    invoke<ChatLineDto[]>("thread", { buffer, root });
  resolveMsgid = (buffer: BufferRef, prefix: string) =>
    invoke<string>("resolve_msgid", { buffer, prefix });

  devInfo = (network: string) => invoke<DevNetworkDto>("dev_info", { network });
  devCheckKey = (network: string) => invoke<KeyStatusDto>("dev_check_key", { network });

  // phase R (C14–C21)
  catchUp = (limit: number) => invoke<CatchUpDto>("catch_up", { limit });
  since = (buffer: BufferRef, sinceSeq: number | null, limit: number) =>
    invoke<BufferCatchUpDto>("since", { buffer, sinceSeq, limit });
  markAllRead = (network: string | null) => invoke<void>("mark_all_read", { network });
  followThread = (buffer: BufferRef, msg: string) => invoke<ThreadSummaryDto>("follow_thread", { buffer, msg });
  unfollowThread = (buffer: BufferRef, msg: string) => invoke<ThreadSummaryDto>("unfollow_thread", { buffer, msg });
  markThreadRead = (buffer: BufferRef, msg: string) => invoke<void>("mark_thread_read", { buffer, msg });
  threadSummaries = (buffer: BufferRef) => invoke<ThreadSummaryDto[]>("thread_summaries", { buffer });
  threadSummary = (buffer: BufferRef, msg: string) => invoke<ThreadSummaryDto>("thread_summary", { buffer, msg });
  followedThreads = () => invoke<ThreadSummaryDto[]>("followed_threads");
  setNotify = (buffer: BufferRef, level: NotifyLevelDto) => invoke<void>("set_notify", { buffer, level });
  addHighlight = (network: string, word: string) => invoke<string[]>("add_highlight", { network, word });
  removeHighlight = (network: string, word: string) => invoke<string[]>("remove_highlight", { network, word });
  highlights = (network: string) => invoke<string[]>("highlights", { network });
  markCompared = (network: string, nick: string) => invoke<MemberDto>("mark_compared", { network, nick });
  unmarkCompared = (network: string, nick: string) => invoke<void>("unmark_compared", { network, nick });
  comparedMarks = (network: string) => invoke<ComparedMarkDto[]>("compared_marks", { network });
  createInviteWithNote = (network: string, note: string | null) => invoke<string>("create_invite_with_note", { network, note });
  setInviteNote = (network: string, id: string, note: string | null) => invoke<void>("set_invite_note", { network, id, note });
  messagePath = (buffer: BufferRef, id: string) => invoke<MessagePathDto>("message_path", { buffer, id });
}
