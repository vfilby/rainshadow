// Backend over the Tauri bridge (src-tauri/src/bridge.rs). Thin: one invoke per method.
// Tauri maps camelCase JS argument names to the snake_case Rust parameters.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Backend, Unsubscribe } from "./backend";
import type {
  AppInfoDto,
  BufferDto,
  BufferRef,
  ChannelDto,
  ChatLineDto,
  Command,
  EventDto,
  MemberDto,
  NetworkDto,
  ServerDto,
} from "./bindings";

export const EVENT_CHANNEL = "rookery://event";

export class TauriBackend implements Backend {
  readonly kind = "tauri" as const;

  async onEvent(handler: (e: EventDto) => void): Promise<Unsubscribe> {
    return listen<EventDto>(EVENT_CHANNEL, (msg) => handler(msg.payload));
  }

  appInfo = () => invoke<AppInfoDto>("app_info");
  parseCommand = (input: string) => invoke<Command>("parse_command", { input });
  commandHelp = () => invoke<Array<[string, string]>>("command_help");
  pollNow = () => invoke<void>("poll_now");

  servers = () => invoke<ServerDto[]>("servers");
  addServer = (url: string, token: string) =>
    invoke<ServerDto>("add_server", { url, token });

  networks = () => invoke<NetworkDto[]>("networks");
  createNetwork = (serverUrl: string | null, name: string, nick: string) =>
    invoke<string>("create_network", { serverUrl, name, nick });
  createInvite = (network: string) => invoke<string>("create_invite", { network });
  joinNetwork = (link: string, nick: string) => invoke<void>("join_network", { link, nick });
  setNick = (network: string, nick: string) => invoke<void>("set_nick", { network, nick });
  setOp = (network: string, nick: string, grant: boolean) =>
    invoke<void>("set_op", { network, nick, grant });

  listChannels = (network: string) =>
    invoke<ChannelDto[]>("list_channels", { network });
  createChannel = (network: string, name: string, inviteOnly: boolean) =>
    invoke<BufferRef>("create_channel", { network, name, inviteOnly });
  joinChannel = (network: string, name: string) =>
    invoke<BufferRef>("join_channel", { network, name });
  invite = (channel: BufferRef, nick: string) => invoke<void>("invite", { channel, nick });
  part = (buffer: BufferRef, reason: string | null) => invoke<void>("part", { buffer, reason });
  setTopic = (channel: BufferRef, topic: string) => invoke<void>("set_topic", { channel, topic });

  openQuery = (network: string, nick: string) => invoke<BufferRef>("open_query", { network, nick });

  send = (buffer: BufferRef, text: string, replyTo: string | null) =>
    invoke<string>("send", { buffer, text, replyTo });
  sendAction = (buffer: BufferRef, text: string, replyTo: string | null) =>
    invoke<string>("send_action", { buffer, text, replyTo });
  edit = (buffer: BufferRef, target: string, text: string) =>
    invoke<void>("edit", { buffer, target, text });
  react = (buffer: BufferRef, target: string, emoji: string, remove: boolean) =>
    invoke<void>("react", { buffer, target, emoji, remove });

  buffers = () => invoke<BufferDto[]>("buffers");
  markRead = (buffer: BufferRef) => invoke<void>("mark_read", { buffer });
  names = (buffer: BufferRef) => invoke<MemberDto[]>("names", { buffer });
  whois = (network: string, nick: string) =>
    invoke<MemberDto>("whois", { network, nick });
  history = (buffer: BufferRef, limit: number) =>
    invoke<ChatLineDto[]>("history", { buffer, limit });
  thread = (buffer: BufferRef, root: string) =>
    invoke<ChatLineDto[]>("thread", { buffer, root });
  resolveMsgid = (buffer: BufferRef, prefix: string) =>
    invoke<string>("resolve_msgid", { buffer, prefix });
}
