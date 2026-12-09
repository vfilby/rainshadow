// The frontend's view of rookery: one interface, two implementations.
//
// * TauriBackend – the real app: `invoke` into src-tauri/src/bridge.rs, events on
//   "rookery://event". Keys and MLS state never reach JS.
// * MockBackend  – canned networks and bots for `pnpm dev` in a plain browser and for
//   Playwright tests. Same semantics as the TUI's FakeBackend.
//
// Method names and arguments mirror the bridge commands 1:1 (GUI.md §7). Errors reject
// with an ErrorDto ({ kind, message }).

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

export type * from "./bindings";

export type Unsubscribe = () => void;

export interface Backend {
  /** "tauri" or "mock" – shown in the About box and used by tests. */
  readonly kind: "tauri" | "mock";

  /** Subscribe to core events. Call the returned function to stop. */
  onEvent(handler: (e: EventDto) => void): Promise<Unsubscribe>;

  // app
  appInfo(): Promise<AppInfoDto>;
  /** Shared slash-command parser (rookery-commands). Rejects {kind:"usage"|"empty"}. */
  parseCommand(input: string): Promise<Command>;
  commandHelp(): Promise<Array<[string, string]>>;
  pollNow(): Promise<void>;

  // servers
  servers(): Promise<ServerDto[]>;
  addServer(url: string, token: string): Promise<ServerDto>;

  // networks
  networks(): Promise<NetworkDto[]>;
  createNetwork(serverUrl: string | null, name: string, nick: string): Promise<string>;
  createInvite(network: string): Promise<string>;
  joinNetwork(link: string, nick: string): Promise<void>;
  setNick(network: string, nick: string): Promise<void>;
  setOp(network: string, nick: string, grant: boolean): Promise<void>;

  // channels
  listChannels(network: string): Promise<ChannelDto[]>;
  createChannel(network: string, name: string, inviteOnly: boolean): Promise<BufferRef>;
  joinChannel(network: string, name: string): Promise<BufferRef>;
  invite(channel: BufferRef, nick: string): Promise<void>;
  part(buffer: BufferRef, reason: string | null): Promise<void>;
  setTopic(channel: BufferRef, topic: string): Promise<void>;

  // queries
  openQuery(network: string, nick: string): Promise<BufferRef>;

  // messages (msgids are full 64-hex; resolve prefixes with resolveMsgid)
  send(buffer: BufferRef, text: string, replyTo: string | null): Promise<string>;
  sendAction(buffer: BufferRef, text: string, replyTo: string | null): Promise<string>;
  edit(buffer: BufferRef, target: string, text: string): Promise<void>;
  react(buffer: BufferRef, target: string, emoji: string, remove: boolean): Promise<void>;

  // local state
  buffers(): Promise<BufferDto[]>;
  markRead(buffer: BufferRef): Promise<void>;
  names(buffer: BufferRef): Promise<MemberDto[]>;
  whois(network: string, nick: string): Promise<MemberDto>;
  history(buffer: BufferRef, limit: number): Promise<ChatLineDto[]>;
  thread(buffer: BufferRef, root: string): Promise<ChatLineDto[]>;
  resolveMsgid(buffer: BufferRef, prefix: string): Promise<string>;
}

/** Stable string key for a buffer (Map keys, DOM ids, routing). */
export function bufferKey(b: BufferRef): string {
  switch (b.kind) {
    case "status":
      return "status";
    case "network":
      return `net:${b.network}`;
    case "channel":
      return `chan:${b.network}:${b.name}`;
    case "query":
      return `query:${b.network}:${b.peer}`;
  }
}

export function sameBuffer(a: BufferRef, b: BufferRef): boolean {
  return bufferKey(a) === bufferKey(b);
}

/** The network a buffer belongs to, if any. */
export function bufferNetwork(b: BufferRef): string | null {
  return b.kind === "status" ? null : b.network;
}

/** Short msgid prefix as shown in the UI (6 hex, like the TUI). */
export function shortId(id: string): string {
  return id.slice(0, 6);
}
