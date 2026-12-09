// In-browser fake rookery for `pnpm dev` and Playwright tests (no server, no crypto).
// Same canned world as the TUI's FakeBackend (crates/rookery-tui/src/fake.rs): you are
// "huginn" on two networks; bots answer your messages (threaded if they end in "?").
//
// Fidelity rules: event ordering and error kinds match the real bridge (BufferOpened before
// a switch, local echo as a Line event, LineUpdated on the parent when reply_count changes).
// The slash-command parser here is a small approximation of rookery-commands; the real one
// runs in Rust under Tauri.

import type { Backend, Unsubscribe } from "./backend";
import { bufferKey } from "./backend";
import type {
  AppInfoDto,
  BufferDto,
  BufferRef,
  ChannelDto,
  ChatLineDto,
  Command,
  ErrorDto,
  EventDto,
  LineKindDto,
  MemberDto,
  NetworkDto,
  ServerDto,
} from "./bindings";

const SERVER = "http://127.0.0.1:7878";
const BOT_LINES = [
  "caw.",
  "nevermore.",
  "noted, flying it over to the drop",
  "quoth the raven: lgtm",
  "the mailbox rotated; read you on the next epoch",
];

function err(kind: string, message: string): ErrorDto {
  return { kind, message };
}

let seq = 0;
function hex(n: number): string {
  let s = "";
  for (let i = 0; i < n; i++) s += ((seq * 7919 + i * 104729 + Date.now()) % 16).toString(16);
  seq++;
  return s;
}
function fp(): string {
  return hex(32).match(/.{4}/g)!.join(" ");
}

interface Net {
  dto: NetworkDto;
  members: MemberDto[];
  channels: ChannelDto[];
}

export interface MockOptions {
  /** Delay before bots answer (ms). Tests set 0. */
  botDelayMs?: number;
  /** Start with no servers or networks (first-run flow). */
  empty?: boolean;
}

export class MockBackend implements Backend {
  readonly kind = "mock" as const;
  private listeners = new Set<(e: EventDto) => void>();
  private servers_: ServerDto[] = [];
  private nets = new Map<string, Net>();
  private bufs = new Map<string, BufferDto>();
  private lines = new Map<string, ChatLineDto[]>();
  private botDelay: number;
  private now = Date.now() - 3_600_000;

  constructor(opts: MockOptions = {}) {
    this.botDelay = opts.botDelayMs ?? 700;
    this.openBuffer({ kind: "status" }, "status", null, false);
    if (!opts.empty) this.seed();
  }

  // ----- events -----

  async onEvent(handler: (e: EventDto) => void): Promise<Unsubscribe> {
    this.listeners.add(handler);
    return () => this.listeners.delete(handler);
  }

  private emit(e: EventDto) {
    for (const l of this.listeners) l(e);
  }

  // ----- world building -----

  private member(nick: string, op: boolean, isMe: boolean): MemberDto {
    return { id: `m-${nick}-${hex(6)}`, nick, op, fingerprint: fp(), is_me: isMe };
  }

  private addNet(name: string, nick: string, op: boolean, others: MemberDto[]): Net {
    const id = hex(32);
    const me = this.member(nick, op, true);
    const net: Net = {
      dto: {
        id,
        name,
        server_url: SERVER,
        my_member: me.id,
        my_nick: nick,
        my_fingerprint: me.fingerprint,
        i_am_op: op,
        member_count: others.length + 1,
      },
      members: [me, ...others],
      channels: [],
    };
    this.nets.set(id, net);
    this.openBuffer({ kind: "network", network: id }, name, null, false);
    return net;
  }

  private openBuffer(id: BufferRef, title: string, topic: string | null, inviteOnly: boolean): BufferDto {
    const k = bufferKey(id);
    let b = this.bufs.get(k);
    if (!b) {
      b = { id, title, topic, unread: 0, invite_only: inviteOnly };
      this.bufs.set(k, b);
      this.lines.set(k, []);
      this.emit({ type: "buffer_opened", buffer: b });
    }
    return b;
  }

  private push(buffer: BufferRef, from: MemberDto | null, nick: string, kind: LineKindDto, text: string, replyTo: string | null): ChatLineDto {
    this.now += 37_000;
    const line: ChatLineDto = {
      id: kind === "notice" ? null : hex(64),
      buffer,
      from: from?.id ?? null,
      nick,
      ts_ms: kind === "notice" ? Date.now() : Math.min(this.now, Date.now()),
      kind,
      text,
      reply_to: replyTo,
      reply_count: 0,
      edited: false,
      reactions: [],
      mine: from?.is_me ?? false,
    };
    const k = bufferKey(buffer);
    this.lines.get(k)!.push(line);
    const b = this.bufs.get(k)!;
    if (!line.mine) b.unread++;
    this.emit({ type: "line", line });
    // reply counts up the ancestor chain
    let parent = replyTo;
    while (parent) {
      const p = this.lines.get(k)!.find((l) => l.id === parent);
      if (!p) break;
      p.reply_count++;
      this.emit({ type: "line_updated", line: p });
      parent = p.reply_to;
    }
    return line;
  }

  private notice(buffer: BufferRef, marker: string, text: string) {
    return this.push(buffer, null, marker, "notice", text, null);
  }

  private seed() {
    this.servers_.push({ url: SERVER, ttl_secs: 14 * 86400 });
    const mun = this.member("muninn", true, false);
    const corvus = this.member("corvus", false, false);
    const poe = this.member("poe", false, false);
    const lenore = this.member("lenore", false, false);
    const corv = this.addNet("corvidae", "huginn", true, [mun, corvus, poe, lenore]);
    const nid = corv.dto.id;
    corv.channels = [
      { name: "#general", topic: "Nevermore · be kind to the flock", invite_only: false, joined: true, member_count: 5 },
      { name: "#lore", topic: "myths, omens, Odin's ravens", invite_only: false, joined: false, member_count: null },
      { name: "#nest", topic: "ops only", invite_only: true, joined: true, member_count: 2 },
    ];
    this.notice({ kind: "network", network: nid }, "--", "network corvidae: 5 members, you are an op");

    const general: BufferRef = { kind: "channel", network: nid, name: "#general" };
    this.openBuffer(general, "#general", "Nevermore · be kind to the flock", false);
    this.notice(general, "-->", "huginn joined #general");
    this.notice(general, "--", "topic: Nevermore · be kind to the flock (set by muninn)");
    const root = this.push(general, mun, "muninn", "privmsg", "has anyone seen a stale join slot after an external commit?", null);
    this.push(general, corvus, "corvus", "privmsg", "only when the committer went offline before republishing", root.id);
    const r2 = this.push(general, poe, "poe", "privmsg", "quoth the server: 409", root.id);
    this.push(general, lenore, "lenore", "action", "caws approvingly", null);
    this.push(general, mun, "muninn", "privmsg", "huginn: can you look at the GroupInfo republish path?", null);
    this.push(general, corvus, "corvus", "privmsg", "mailboxes rotate every epoch, so the server can't link them", null);
    r2.reactions.push({ emoji: "🪶", nicks: ["huginn", "lenore"] });

    const nest: BufferRef = { kind: "channel", network: nid, name: "#nest" };
    this.openBuffer(nest, "#nest", "ops only", true);
    this.notice(nest, "-->", "huginn created #nest (+i)");

    const q: BufferRef = { kind: "query", network: nid, peer: mun.id };
    this.openBuffer(q, "muninn", null, false);
    this.push(q, mun, "muninn", "privmsg", "thought and memory, reporting in", null);
    this.push(q, corv.members[0]!, "huginn", "privmsg", "flying out at dawn", null);

    const sent = this.member("sentinel", true, false);
    const nw = this.addNet("night-watch", "huginn", false, [sent]);
    nw.channels = [{ name: "#watch", topic: "all quiet", invite_only: false, joined: true, member_count: 2 }];
    const w: BufferRef = { kind: "channel", network: nw.dto.id, name: "#watch" };
    this.openBuffer(w, "#watch", "all quiet", false);
    this.push(w, sent, "sentinel", "privmsg", "all quiet on the wall", null);
  }

  // ----- helpers -----

  private net(id: string): Net {
    const n = this.nets.get(id);
    if (!n) throw err("no_such_network", "no such network");
    return n;
  }
  private me(net: Net): MemberDto {
    return net.members.find((m) => m.is_me)!;
  }
  private buf(b: BufferRef): BufferDto {
    const x = this.bufs.get(bufferKey(b));
    if (!x) throw err("no_such_buffer", "no such buffer");
    return x;
  }
  private botReply(buffer: BufferRef, text: string, mine: ChatLineDto) {
    if (buffer.kind === "status") return;
    const net = this.net(buffer.network);
    const bots = net.members.filter((m) => !m.is_me);
    const bot = buffer.kind === "query" ? bots.find((m) => m.id === buffer.peer) : bots[seq % bots.length];
    if (!bot) return;
    const reply = BOT_LINES[seq % BOT_LINES.length]!;
    setTimeout(
      () => this.push(buffer, bot, bot.nick, "privmsg", reply, text.trim().endsWith("?") ? mine.id : null),
      this.botDelay,
    );
  }

  // ----- Backend -----

  async appInfo(): Promise<AppInfoDto> {
    return { version: "0.0.1-mock", data_dir: "(in-memory mock)", poll_ms: 2000 };
  }

  async parseCommand(input: string): Promise<Command> {
    return parseMock(input);
  }

  async commandHelp(): Promise<Array<[string, string]>> {
    return MOCK_HELP;
  }

  async pollNow(): Promise<void> {}

  async servers() {
    return [...this.servers_];
  }

  async addServer(url: string, token: string): Promise<ServerDto> {
    if (!/^https?:\/\//.test(url)) throw err("invalid", "invalid input: server url must start with http:// or https://");
    if (!token.trim()) throw err("invalid", "invalid input: write token required");
    const s = { url: url.replace(/\/$/, ""), ttl_secs: 14 * 86400 };
    if (!this.servers_.some((x) => x.url === s.url)) this.servers_.push(s);
    this.emit({ type: "status", buffer: { kind: "status" }, text: `server ${s.url} added` });
    return s;
  }

  async networks() {
    return [...this.nets.values()].map((n) => ({ ...n.dto, member_count: n.members.length }));
  }

  async createNetwork(_serverUrl: string | null, name: string, nick: string): Promise<string> {
    if (this.servers_.length === 0) throw err("no_server", "no server configured; use /server add <url> <token>");
    const n = this.addNet(name, nick, true, []);
    this.notice({ kind: "network", network: n.dto.id }, "--", `created network ${name}; you are ${nick} (@)`);
    return n.dto.id;
  }

  async createInvite(network: string): Promise<string> {
    const n = this.net(network);
    if (!n.dto.i_am_op) throw err("not_permitted", "not permitted: only ops can invite to the network");
    return `rookery://127.0.0.1:7878/join?v=1&tls=0&tok=${hex(32)}&s=${hex(43)}&fp=${hex(22)}`;
  }

  async joinNetwork(link: string, nick: string): Promise<void> {
    const clean = link.replace(/[\s─-╿]/g, "");
    if (!clean.startsWith("rookery://")) throw err("protocol", "protocol: not rookery://");
    if (!nick.trim()) throw err("invalid", "invalid input: nick required");
    this.emit({ type: "status", buffer: { kind: "status" }, text: "join request sent; waiting for the inviter to accept" });
    setTimeout(() => {
      const n = this.addNet(`flock-${hex(3)}`, nick, false, [this.member("inviter", true, false)]);
      this.emit({ type: "network_joined", network: n.dto });
    }, this.botDelay);
  }

  async setNick(network: string, nick: string) {
    const n = this.net(network);
    if (n.members.some((m) => m.nick === nick && !m.is_me)) throw err("invalid", `invalid input: nick ${nick} is taken`);
    const old = n.dto.my_nick;
    this.me(n).nick = nick;
    n.dto.my_nick = nick;
    this.notice({ kind: "network", network }, "--", `${old} is now known as ${nick}`);
    this.emit({ type: "members_changed", buffer: { kind: "network", network } });
  }

  async setOp(network: string, nick: string, grant: boolean) {
    const n = this.net(network);
    if (!n.dto.i_am_op) throw err("not_permitted", "not permitted: you are not an op");
    const m = n.members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    m.op = grant;
    this.notice({ kind: "network", network }, "--", `mode ${grant ? "+o" : "-o"} ${nick} by ${n.dto.my_nick}`);
    this.emit({ type: "members_changed", buffer: { kind: "network", network } });
  }

  async listChannels(network: string) {
    return this.net(network).channels.filter((c) => !c.invite_only || c.joined);
  }

  async createChannel(network: string, name: string, inviteOnly: boolean): Promise<BufferRef> {
    const n = this.net(network);
    const chan = name.startsWith("#") ? name.toLowerCase() : `#${name.toLowerCase()}`;
    if (n.channels.some((c) => c.name === chan)) throw err("invalid", `invalid input: ${chan} already exists`);
    n.channels.push({ name: chan, topic: "", invite_only: inviteOnly, joined: true, member_count: 1 });
    const id: BufferRef = { kind: "channel", network, name: chan };
    this.openBuffer(id, chan, null, inviteOnly);
    this.notice(id, "-->", `${n.dto.my_nick} created ${chan}${inviteOnly ? " (+i)" : ""}`);
    if (!inviteOnly) this.emit({ type: "directory_changed", network });
    return id;
  }

  async joinChannel(network: string, name: string): Promise<BufferRef> {
    const n = this.net(network);
    const chan = name.startsWith("#") ? name.toLowerCase() : `#${name.toLowerCase()}`;
    const c = n.channels.find((x) => x.name === chan && !x.invite_only);
    if (!c) throw err("no_such_channel", `no such channel ${chan}`);
    c.joined = true;
    const id: BufferRef = { kind: "channel", network, name: chan };
    this.openBuffer(id, chan, c.topic || null, false);
    this.notice(id, "-->", `${n.dto.my_nick} joined ${chan}`);
    if (c.topic) this.emit({ type: "topic", buffer: id, topic: c.topic, by: null });
    return id;
  }

  async invite(channel: BufferRef, nick: string) {
    if (channel.kind !== "channel") throw err("invalid", "invalid input: /invite needs a channel");
    const n = this.net(channel.network);
    if (!n.members.some((m) => m.nick === nick)) throw err("no_such_nick", `no such nick ${nick}`);
    this.notice(channel, "-->", `${nick} was invited by ${n.dto.my_nick}`);
    this.emit({ type: "members_changed", buffer: channel });
  }

  async part(buffer: BufferRef, reason: string | null) {
    if (buffer.kind !== "channel" && buffer.kind !== "query")
      throw err("invalid", "invalid input: can only /part channels and queries");
    if (buffer.kind === "channel") {
      const c = this.net(buffer.network).channels.find((x) => x.name === buffer.name);
      if (c) c.joined = false;
    }
    void reason;
    this.bufs.delete(bufferKey(buffer));
    this.lines.delete(bufferKey(buffer));
    this.emit({ type: "buffer_closed", buffer });
  }

  async setTopic(channel: BufferRef, topic: string) {
    if (channel.kind !== "channel") throw err("invalid", "invalid input: /topic needs a channel");
    const n = this.net(channel.network);
    const c = n.channels.find((x) => x.name === channel.name);
    if (c) c.topic = topic;
    this.buf(channel).topic = topic;
    this.emit({ type: "topic", buffer: channel, topic, by: n.dto.my_nick });
    this.notice(channel, "--", `${n.dto.my_nick} set the topic: ${topic}`);
  }

  async openQuery(network: string, nick: string): Promise<BufferRef> {
    const n = this.net(network);
    const m = n.members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    if (m.is_me) throw err("invalid", "invalid input: that's you");
    const id: BufferRef = { kind: "query", network, peer: m.id };
    this.openBuffer(id, m.nick, null, false);
    return id;
  }

  private sendLine(buffer: BufferRef, text: string, replyTo: string | null, kind: LineKindDto): string {
    if (buffer.kind === "status") throw err("invalid", "invalid input: can't send to status");
    this.buf(buffer);
    const n = this.net(buffer.network);
    const line = this.push(buffer, this.me(n), n.dto.my_nick, kind, text, replyTo);
    this.botReply(buffer, text, line);
    return line.id!;
  }

  async send(buffer: BufferRef, text: string, replyTo: string | null) {
    return this.sendLine(buffer, text, replyTo, "privmsg");
  }

  async sendAction(buffer: BufferRef, text: string, replyTo: string | null) {
    return this.sendLine(buffer, text, replyTo, "action");
  }

  async edit(buffer: BufferRef, target: string, text: string) {
    const l = this.lines.get(bufferKey(buffer))?.find((x) => x.id === target);
    if (!l) throw err("no_such_msgid", `no message matches "${target.slice(0, 6)}"`);
    if (!l.mine) throw err("not_permitted", "not permitted: you can only edit your own messages");
    l.text = text;
    l.edited = true;
    this.emit({ type: "line_updated", line: l });
  }

  async react(buffer: BufferRef, target: string, emoji: string, remove: boolean) {
    if (buffer.kind === "status") throw err("invalid", "invalid input: no reactions in status");
    const l = this.lines.get(bufferKey(buffer))?.find((x) => x.id === target);
    if (!l) throw err("no_such_msgid", `no message matches "${target.slice(0, 6)}"`);
    const me = this.net(buffer.network).dto.my_nick;
    let r = l.reactions.find((x) => x.emoji === emoji);
    if (remove) {
      if (r) r.nicks = r.nicks.filter((n) => n !== me);
      l.reactions = l.reactions.filter((x) => x.nicks.length > 0);
    } else {
      if (!r) l.reactions.push((r = { emoji, nicks: [] }));
      if (!r.nicks.includes(me)) r.nicks.push(me);
    }
    this.emit({ type: "line_updated", line: l });
  }

  async buffers() {
    return [...this.bufs.values()].map((b) => ({ ...b }));
  }

  async markRead(buffer: BufferRef) {
    const b = this.bufs.get(bufferKey(buffer));
    if (b) b.unread = 0;
  }

  async names(buffer: BufferRef): Promise<MemberDto[]> {
    if (buffer.kind === "status") throw err("invalid", "invalid input: no names in status");
    const n = this.net(buffer.network);
    if (buffer.kind === "query") return n.members.filter((m) => m.is_me || m.id === buffer.peer);
    if (buffer.kind === "channel") {
      const c = n.channels.find((x) => x.name === buffer.name);
      return n.members.slice(0, Math.max(1, c?.member_count ?? n.members.length));
    }
    return [...n.members];
  }

  async whois(network: string, nick: string) {
    const m = this.net(network).members.find((x) => x.nick === nick);
    if (!m) throw err("no_such_nick", `no such nick ${nick}`);
    return m;
  }

  async history(buffer: BufferRef, limit: number) {
    const ls = this.lines.get(bufferKey(buffer));
    if (!ls) throw err("no_such_buffer", "no such buffer");
    return ls.slice(-limit);
  }

  async thread(buffer: BufferRef, root: string) {
    const ls = this.lines.get(bufferKey(buffer)) ?? [];
    const ids = new Set([root]);
    const out: ChatLineDto[] = [];
    for (const l of ls) {
      if ((l.id && ids.has(l.id)) || (l.reply_to && ids.has(l.reply_to))) {
        if (l.id) ids.add(l.id);
        out.push(l);
      }
    }
    if (out.length === 0) throw err("no_such_msgid", `no message matches "${root.slice(0, 6)}"`);
    return out;
  }

  async resolveMsgid(buffer: BufferRef, prefix: string) {
    if (prefix.length < 4) throw err("invalid", "invalid input: msgid prefix needs at least 4 hex chars");
    const hits = (this.lines.get(bufferKey(buffer)) ?? []).filter((l) => l.id?.startsWith(prefix.toLowerCase()));
    if (hits.length === 0) throw err("no_such_msgid", `no message matches "${prefix}"`);
    if (hits.length > 1) throw err("ambiguous_msgid", `message id prefix "${prefix}" is ambiguous`);
    return hits[0]!.id!;
  }
}

// ----- approximate slash-command parser (the real one is rookery-commands, in Rust) -----

const MOCK_HELP: Array<[string, string]> = [
  ["server", "/server add <url> <token> | /server list"],
  ["network", "/network create <name> [nick] | invite | join [<link>] <nick> | list"],
  ["nick", "/nick <nick>"],
  ["join", "/join #chan [+i]"],
  ["invite", "/invite <nick> [#chan]"],
  ["part", "/part [reason]"],
  ["topic", "/topic [text]"],
  ["list", "/list"],
  ["names", "/names"],
  ["whois", "/whois <nick>"],
  ["query", "/query <nick>"],
  ["msg", "/msg <nick|#chan> <text>"],
  ["me", "/me <text>"],
  ["reply", "/reply <msgid-prefix> <text>"],
  ["thread", "/thread <msgid-prefix>"],
  ["edit", "/edit <msgid-prefix> <text>"],
  ["react", "/react <msgid-prefix> <emoji>"],
  ["op", "/op <nick>"],
  ["deop", "/deop <nick>"],
  ["help", "/help [command]"],
];

function chan(s: string): string {
  const t = s.trim().toLowerCase();
  return t.startsWith("#") ? t : `#${t}`;
}

export function parseMock(input: string): Command {
  const line = input.replace(/[\r\n]+$/, "");
  if (!line.trim()) throw err("empty", "");
  if (!line.startsWith("/")) return { kind: "say", args: line };
  if (line.startsWith("//")) return { kind: "say", args: line.slice(1) };
  const [rawName = "", ...rest] = line.slice(1).split(/\s+/);
  const name = rawName.toLowerCase();
  const args = line.slice(1 + rawName.length).trim();
  const usage = () => err("usage", `usage: ${MOCK_HELP.find(([n]) => n === name)?.[1] ?? `unknown command /${name} (try /help)`}`);
  const one = () => {
    if (!args || /\s/.test(args)) throw usage();
    return args;
  };
  const two = () => {
    const m = /^(\S+)\s+(.+)$/.exec(args);
    if (!m) throw usage();
    return [m[1]!, m[2]!] as const;
  };
  switch (name) {
    case "me":
      if (!args) throw usage();
      return { kind: "me", args };
    case "join": {
      const [c, mode] = args.split(/\s+/);
      if (!c) throw usage();
      return { kind: "join", args: { channel: chan(c), invite_only: mode === "+i" } };
    }
    case "part":
      return { kind: "part", args: args || null };
    case "topic":
      return { kind: "topic", args: args || null };
    case "nick":
      return { kind: "nick", args: one() };
    case "query":
      return { kind: "query", args: one() };
    case "whois":
      return { kind: "whois", args: one() };
    case "op":
      return { kind: "op", args: one() };
    case "deop":
      return { kind: "deop", args: one() };
    case "thread":
      return { kind: "thread", args: one() };
    case "list":
      return { kind: "list" };
    case "names":
      return { kind: "names" };
    case "msg": {
      const [target, text] = two();
      return { kind: "msg", args: { target, text } };
    }
    case "reply": {
      const [prefix, text] = two();
      return { kind: "reply", args: { prefix, text } };
    }
    case "edit": {
      const [prefix, text] = two();
      return { kind: "edit", args: { prefix, text } };
    }
    case "react": {
      const [prefix, emoji] = two();
      return { kind: "react", args: { prefix, emoji } };
    }
    case "invite": {
      const [nick, c] = args.split(/\s+/);
      if (!nick) throw usage();
      return { kind: "invite", args: { nick, channel: c ? chan(c) : null } };
    }
    case "help":
      return { kind: "help", args: args || null };
    case "network": {
      const [sub = "", ...r] = args.split(/\s+/);
      if (sub === "invite") return { kind: "network_invite" };
      if (sub === "list" || sub === "") return { kind: "network_list" };
      if (sub === "create" && r[0]) return { kind: "network_create", args: { name: r[0], nick: r[1] ?? null } };
      if (sub === "join" && r.length >= 1) {
        const nick = r[r.length - 1]!;
        const link = r.slice(0, -1).join(" ");
        return { kind: "network_join", args: { link: link || null, nick } };
      }
      throw usage();
    }
    case "server": {
      const [sub = "", url, token] = args.split(/\s+/);
      if (sub === "list" || sub === "") return { kind: "server_list" };
      if (sub === "add" && url && token) return { kind: "server_add", args: { url, token } };
      throw usage();
    }
    default:
      throw usage();
  }
}
