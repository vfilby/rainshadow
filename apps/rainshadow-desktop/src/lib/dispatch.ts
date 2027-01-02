// Composer → action. Mirrors the TUI's `App::submit` / `exec`
// (crates/rainshadow-tui/src/app.rs): the shared parser (rainshadow-commands, via the bridge's
// `parse_command`) produces a Command; we turn it into bridge calls. Where the GUI has a
// dialog for something (invite, /list, /whois, leave…) the command opens it instead of
// printing text.

import type { BufferRef } from "./api";
import { bufferKey, type Command } from "./api";
import { changeMyAvatar } from "./avatar";
import { chanName, cleanLink, hasInviteLink, isCreationLink } from "./format";
import { keys } from "./platform";
import { type AppState, errKind, errText, threadRoot } from "./state/app.svelte";

export interface Target {
  /** Buffer the composer belongs to (thread panel → the thread's buffer). */
  buffer: BufferRef;
  /** Thread root when typing in the thread panel (messages become replies). */
  threadRoot: string | null;
}

class Fail extends Error {}
const fail = (m: string): never => {
  throw new Fail(m);
};

function needNet(t: Target): string {
  if (t.buffer.kind === "status") {
    return fail("no network here; pick one in the sidebar, or /network create <creation link> <name> / /network join <link> <nick>");
  }
  return t.buffer.network;
}

function needChat(t: Target): BufferRef {
  if (t.buffer.kind === "status") return fail(`this is the status buffer; switch to a channel or query (${keys("⌘K")})`);
  if (t.buffer.kind === "network") return fail(`this is the network buffer; switch to a channel or query (${keys("⌘K")})`);
  return t.buffer;
}

/**
 * The channel a command names (`#chan` or `#chan~tag`, resolved among mine by the core: a
 * channel is its group, never its name), or the current one.
 */
async function needChannel(app: AppState, t: Target, name: string | null): Promise<BufferRef> {
  if (name) return app.backend.resolveChannel(needNet(t), chanName(name));
  if (t.buffer.kind === "channel") return t.buffer;
  return fail("run it in a channel, or name one: #chan");
}

/** Channel management commands act on the channel you're in. */
function hereChannel(t: Target, cmd: string): BufferRef & { kind: "channel" } {
  if (t.buffer.kind !== "channel") return fail(`${cmd} works in channels`);
  return t.buffer;
}

/**
 * Parse and run one composer input. Resolves to null on success or the error text to show
 * under the composer (usage errors, command failures).
 */
export async function submit(app: AppState, input: string, t: Target): Promise<string | null> {
  let cmd: Command;
  try {
    cmd = await app.backend.parseCommand(input);
  } catch (e) {
    return errKind(e) === "empty" ? null : errText(e);
  }
  try {
    await exec(app, cmd, t);
    return null;
  } catch (e) {
    return errText(e);
  }
}

async function resolve(app: AppState, b: BufferRef, prefix: string): Promise<string> {
  return /^[0-9a-f]{64}$/.test(prefix) ? prefix : app.backend.resolveMsgid(b, prefix);
}

/** The line whose file `/save` or `/open` means: the given id, else the selected line's file,
 *  else the most recent file here (in the thread, when typing in the thread panel). */
async function fileLine(app: AppState, b: BufferRef, t: Target, prefix: string | null): Promise<string> {
  if (prefix) return resolve(app, b, prefix);
  const sel = app.selection;
  if (sel && sel.key === bufferKey(b) && sel.line.file && sel.line.id) return sel.line.id;
  const lines = t.threadRoot && app.thread?.root === t.threadRoot ? app.thread.lines : (app.view(bufferKey(b))?.lines ?? []);
  for (let i = lines.length - 1; i >= 0; i--) {
    const l = lines[i]!;
    if (l.file && l.id) return l.id;
  }
  return fail("no file here; give its id: /save <id> or /open <id>");
}

export async function exec(app: AppState, cmd: Command, t: Target): Promise<void> {
  const be = app.backend;
  switch (cmd.kind) {
    case "say": {
      if (t.buffer.kind === "status" && hasInviteLink(cmd.args)) {
        if (isCreationLink(cmd.args)) return fail(`that looks like a creation link; create a network with /network create <link> <name> (or ${keys("⌘N")})`);
        return fail(`that looks like an invite link; join with /network join <link> <nick> (or ${keys("⌘J")})`);
      }
      await be.send(needChat(t), cmd.args, t.threadRoot);
      return;
    }
    case "me":
      await be.sendAction(needChat(t), cmd.args, t.threadRoot);
      return;
    case "server_list": {
      const ss = await be.servers();
      if (ss.length === 0) app.info("no servers yet; they come with creation links (/network create) and invite links (/network join)");
      for (const s of ss) app.info(`server ${s.url}  ttl ${Math.round(s.ttl_secs / 86400)}d`);
      return;
    }
    case "server_move": {
      const n = await be.moveServer(cmd.args.from, cmd.args.to, cmd.args.force);
      await app.refreshNetworks();
      await app.refreshServers();
      app.info(`${n} network(s) now use ${cmd.args.to}`);
      return;
    }
    case "network_create": {
      const nick = cmd.args.nick ?? app.myNick(t.buffer.kind === "status" ? null : t.buffer.network) ?? "orca";
      if (!cmd.args.link) {
        // No link typed: the dialog takes it (paste from the clipboard there), like /network join.
        app.open({ kind: "create_network", value: cmd.args.name, nick });
        return;
      }
      const id = await be.createNetwork(cleanLink(cmd.args.link), cmd.args.name, nick);
      await app.refreshNetworks();
      await app.refreshServers();
      app.goTo({ kind: "network", network: id });
      app.info(`network ${cmd.args.name} created; /network invite (${keys("⌘I")}) to bring people in`, bufferKey({ kind: "network", network: id }));
      return;
    }
    case "network_invite":
      app.open({ kind: "invite", network: needNet(t) });
      return;
    case "network_join": {
      if (!cmd.args.link) {
        app.open({ kind: "join_network", nick: cmd.args.nick });
        return;
      }
      await be.joinNetwork(cleanLink(cmd.args.link), cmd.args.nick);
      app.awaitingJoin = true;
      await app.refreshPending();
      app.info("join request left on the server; waiting for an op's client to admit you…");
      return;
    }
    case "network_list": {
      const nets = await be.networks();
      if (nets.length === 0) app.info("no networks");
      for (const n of nets) app.info(`${n.name}  as ${n.i_am_op ? "@" : ""}${n.my_nick}  (${n.member_count} members, ${n.server_url})`);
      return;
    }
    case "network_leave":
      app.open({ kind: "leave_network", network: needNet(t), value: cmd.args.key ?? undefined });
      return;
    case "network_recover": {
      // The sheet asks for the recovery key (and shows who made the link); with the key typed
      // on the command line it goes straight through.
      if (!cmd.args.link || !cmd.args.key) {
        app.open({ kind: "join_network", value: cmd.args.link ?? "", nick: cmd.args.nick });
        return;
      }
      await be.recoverNetwork(cleanLink(cmd.args.link), cmd.args.key, cmd.args.nick);
      app.awaitingJoin = true;
      await app.refreshPending();
      app.info("recovery request left on the server; waiting for the device that made the link to admit you… your other devices there are removed when it does");
      return;
    }
    case "network_pending": {
      const ps = await be.pendingJoins();
      app.pending = ps;
      if (ps.length === 0) app.info("no joins waiting for an inviter");
      for (const p of ps) app.info(`${p.id}  ${p.nick} on ${p.server_url}  inviter ${p.inviter_fingerprint}  (/network cancel ${p.id})`);
      return;
    }
    case "network_cancel":
      await be.cancelJoin(cmd.args);
      await app.refreshPending();
      return;
    case "network_invites": {
      const net = needNet(t);
      const inv = await be.invites(net);
      if (inv.length === 0) app.info("no invites; /network invite makes one");
      for (const i of inv) app.info(`${i.id}  ${new Date(i.created_ms).toLocaleString()}  ${i.used ? "used" : "unused (/network revoke " + i.id + ")"}`);
      return;
    }
    case "device_link": {
      const net = needNet(t);
      // The sheet shows it as a QR code (for a phone) with a Copy button (for a computer).
      // Nothing goes to the clipboard or into the buffer unasked: the link is a secret.
      const link = await be.createDeviceLink(net);
      app.open({ kind: "device_link", network: net, link });
      return;
    }
    case "device_add": {
      if (!cmd.args) return fail("paste the link from your other device: /device add <link>");
      await be.addDevice(cleanLink(cmd.args));
      app.awaitingJoin = true;
      await app.refreshPending();
      app.info("device request left on the server; your other device answers with a code to type there…");
      return;
    }
    case "device_confirm": {
      // SPEC §3.2: the code the new device shows; a link alone adds nobody.
      const net = await be.confirmDeviceLink(cmd.args);
      app.info(`adding the device that showed ${cmd.args} to you on ${app.net(net)?.name ?? "the network"}; it joins in a moment`);
      return;
    }
    case "device_list": {
      const net = needNet(t);
      const ds = await be.devices(net);
      app.info(`your devices on ${app.net(net)?.name ?? "this network"} (${ds.length}):`);
      for (const d of ds) app.info(`  ${d.name}  ${d.fingerprint}${d.this_device ? "  (this device)" : ""}`);
      app.info("add one with /device link; take one off with /device remove <name or fingerprint>");
      return;
    }
    case "device_remove": {
      const net = needNet(t);
      try {
        await be.removeDevice(net, cmd.args.target, cmd.args.key);
      } catch (e) {
        // SPEC §3.3: gating is on here, so the removal wants the recovery key: ask for it.
        if (errKind(e) !== "recovery_key_required") throw e;
        app.open({ kind: "device_remove", network: net, value: cmd.args.target });
        return;
      }
      app.info("device removed; members' apps take it out of your channels within seconds");
      return;
    }
    // ----- account recovery (SPEC §3.3) -----
    case "recovery_setup": {
      const key = await be.recoverySetup();
      app.open({ kind: "recovery_key", value: key });
      return;
    }
    case "recovery_rotate": {
      if (!cmd.args.key) return fail(`replacing the key needs the current one: /recovery rotate --key <current key>, or Settings (${keys("⌘,")}) → Recovery`);
      const key = await be.recoveryRotate(cmd.args.key);
      app.open({ kind: "recovery_key", value: key, flag: true });
      return;
    }
    case "recovery_status": {
      const s = await be.recoveryStatus();
      if (!s.set_up) {
        app.info(`no recovery key yet: /recovery setup makes one (shown once; write it down), or Settings (${keys("⌘,")}) → Recovery`);
      } else {
        app.info(
          `recovery key set up${s.set_up_ms ? ` on ${new Date(s.set_up_ms).toLocaleDateString()}` : ""}; new networks: removing a device ${s.gating ? "takes" : "doesn't take"} the key${s.key_cached ? "; the key is held in memory for a few minutes (/recovery forget)" : ""}`,
        );
      }
      for (const n of s.networks) {
        const state = n.bound
          ? `protected${n.gating ? ", removing a device takes the key" : ""}`
          : n.waiting_on.length > 0
            ? `not yet: ${n.waiting_on.join(", ")} ${n.waiting_on.length === 1 ? "runs" : "run"} an older rainshadow`
            : s.set_up
              ? "binding shortly"
              : "no key";
        app.info(`  ${n.name}  ${state}`);
      }
      return;
    }
    case "recovery_gating": {
      try {
        await be.setRecoveryGating(cmd.args.on, cmd.args.key);
      } catch (e) {
        if (errKind(e) !== "recovery_key_required") throw e;
        return fail(`${errText(e)}: /recovery gating ${cmd.args.on ? "on" : "off"} --key <your recovery key>, or Settings (${keys("⌘,")}) → Recovery`);
      }
      app.info(cmd.args.on ? "removing one of your devices now takes your recovery key (where your identity is bound)" : "your devices can remove each other again without the key");
      return;
    }
    case "recovery_link": {
      const net = needNet(t);
      const link = await be.createRecoveryLink(net, cmd.args);
      app.open({ kind: "recovery_link", network: net, nick: cmd.args, link });
      return;
    }
    case "recovery_forget":
      await be.forgetRecoveryKey();
      app.info("forgot the recovery key held in memory");
      return;
    case "recovery_skip":
      await be.skipRecovery();
      app.info("won't suggest a recovery key again on this Mac; Settings → Recovery makes one any time");
      return;
    case "device_name":
      await be.setDeviceName(cmd.args);
      app.info(`this device is now called ${cmd.args} on your other devices`);
      return;
    case "device_history":
      // The core says in this buffer how it goes: asked, no answer yet, what arrived.
      needNet(t);
      await be.requestHistory(t.buffer, cmd.args);
      return;
    case "network_kick": {
      const net = needNet(t);
      await be.kickFromNetwork(net, cmd.args.nick, cmd.args.reason);
      app.info(`${cmd.args.nick} removed from ${app.net(net)?.name ?? "the network"}; the network key rotates and they leave every channel`);
      return;
    }
    case "network_revoke":
      await be.revokeInvite(needNet(t), cmd.args);
      app.info(`invite ${cmd.args} revoked`);
      return;
    case "nick":
      await be.setNick(needNet(t), cmd.args);
      await app.refreshNetworks();
      return;
    case "avatar":
      // One picture for every network (SPEC §8.14). The app never reads files by path (no fs
      // access from the webview), so `/avatar <path>` opens the picture picker instead.
      if (cmd.args === null) {
        await app.clearAvatar();
        app.info("picture removed: the default orca shows beside your nick on every network");
      } else {
        app.info("pick the picture in the file picker; it shows beside your nick on every network");
        void changeMyAvatar(app);
      }
      return;
    case "join": {
      const net = needNet(t);
      let b: BufferRef;
      if (cmd.args.closed) {
        b = await be.createChannel(net, cmd.args.channel, true);
      } else {
        try {
          b = await be.joinChannel(net, cmd.args.channel);
        } catch (e) {
          // `#chan~tag` names one of my closed channels; there is nothing to create.
          if (errKind(e) !== "no_such_channel" || cmd.args.channel.includes("~")) throw e;
          b = await be.createChannel(net, cmd.args.channel, false);
        }
      }
      app.goTo(b);
      return;
    }
    case "invite":
      await be.invite(await needChannel(app, t, cmd.args.channel), cmd.args.nick);
      return;
    case "part": {
      const b = t.buffer;
      if (b.kind !== "channel" && b.kind !== "query") return fail("/part works in channels and queries");
      await be.part(b, cmd.args);
      return;
    }
    case "close": {
      if (app.thread) {
        app.closeThread();
        return;
      }
      const b = t.buffer;
      if (b.kind !== "channel" && b.kind !== "query") return fail("can't close this buffer");
      await be.part(b, null);
      return;
    }
    case "topic": {
      if (cmd.args === null) {
        const topic = app.view(bufferKey(t.buffer))?.dto.topic;
        app.info(topic ? `topic: ${topic}` : "no topic set");
        return;
      }
      if (t.buffer.kind !== "channel") return fail("/topic works in channels");
      await be.setTopic(t.buffer, cmd.args);
      return;
    }
    case "rename":
      await be.renameChannel(hereChannel(t, "/rename"), cmd.args); // same buffer, new title
      return;
    case "mode": {
      const ch = hereChannel(t, "/mode");
      if (cmd.args === null) {
        const d = app.view(bufferKey(ch))?.dto;
        const shown = d?.title ?? "this channel";
        app.info(
          d?.closed
            ? `${shown} is secret: not listed; members /invite others`
            : d?.invite_only
              ? `${shown} is invite-only: listed, but only members can add people (/mode open to change)`
              : `${shown} is open: anyone on the network can /join it (/mode invite to change)`,
        );
        return;
      }
      await be.setChannelInviteOnly(ch, cmd.args);
      return;
    }
    case "group": {
      const ch = hereChannel(t, "/group");
      if (cmd.args === null) {
        const d = app.view(bufferKey(ch))?.dto;
        const shown = d?.title ?? "this channel";
        app.info(d?.group ? `${shown} is in the group ${d.group}` : `${shown} isn't in a group (/group <name> files it)`);
        return;
      }
      await be.setChannelGroup(ch, cmd.args);
      return;
    }
    case "ungroup":
      await be.setChannelGroup(hereChannel(t, "/ungroup"), null);
      return;
    // My own sidebar layout (SPEC §8.10): only I see it, on all my devices.
    case "move": {
      if (t.buffer.kind === "channel") await be.stepChannel(t.buffer, cmd.args);
      else if (t.buffer.kind === "network") await be.stepNetwork(t.buffer.network, cmd.args);
      else fail("/move works in channels and network buffers");
      return;
    }
    case "section": {
      const ch = hereChannel(t, "/section");
      await be.moveChannel(ch, cmd.args ?? "", null);
      const shown = app.view(bufferKey(ch))?.dto.title ?? "this channel";
      app.info(cmd.args ? `${shown} is in your section ${cmd.args} (only you see it)` : `${shown} is at the top, in no section`);
      return;
    }
    case "section_move":
    case "section_rename": {
      const ch = hereChannel(t, "/section");
      const name = app.view(bufferKey(ch))?.dto.section ?? fail("this channel is in no section; /section <name> files it");
      if (cmd.kind === "section_move") await be.stepSection(ch.network, name, cmd.args);
      else await be.renameSection(ch.network, name, cmd.args);
      return;
    }
    case "layout_reset":
      await be.resetLayout(needNet(t));
      app.info("back to the shared groups in this network, on all your devices");
      return;
    case "list":
      app.open({ kind: "directory", network: needNet(t) });
      return;
    case "names": {
      const b = needChat(t);
      const ms = [...(await app.refreshMembers(b))].sort(
        (a, c) => Number(c.op) - Number(a.op) || a.nick.toLowerCase().localeCompare(c.nick.toLowerCase()),
      );
      app.shell.openWho("members");
      app.info(`${ms.length} members: ${ms.map((m) => `[${m.op ? "@" : ""}${m.nick}]`).join(" ")}`);
      return;
    }
    case "whois": {
      const net = needNet(t);
      await be.whois(net, cmd.args); // surfaces "no such nick" inline
      app.open({ kind: "whois", network: net, nick: cmd.args });
      return;
    }
    case "query": {
      const b = await be.openQuery(needNet(t), cmd.args);
      app.goTo(b);
      return;
    }
    case "msg": {
      const net = needNet(t);
      const b: BufferRef = cmd.args.target.startsWith("#")
        ? await be.resolveChannel(net, chanName(cmd.args.target))
        : await be.openQuery(net, cmd.args.target);
      await be.send(b, cmd.args.text, null);
      return;
    }
    case "reply": {
      const b = needChat(t);
      const id = await resolve(app, b, cmd.args.prefix);
      await be.send(b, cmd.args.text, id);
      return;
    }
    case "thread": {
      const b = needChat(t);
      const root = await resolve(app, b, cmd.args);
      await app.openThread(b, root);
      return;
    }
    case "edit": {
      const b = needChat(t);
      const id = await resolve(app, b, cmd.args.prefix);
      await be.edit(b, id, cmd.args.text);
      return;
    }
    case "react": {
      const b = needChat(t);
      const id = await resolve(app, b, cmd.args.prefix);
      await toggleReaction(app, b, id, cmd.args.emoji);
      return;
    }
    case "attach": {
      // The app never reads files by path (no fs access from the webview): open the picker.
      needChat(t);
      app.requestComposer({ pick: true, text: cmd.args.caption ?? "" });
      return;
    }
    case "save": {
      const b = needChat(t);
      const id = await fileLine(app, b, t, cmd.args.prefix);
      if (cmd.args.path) app.info("the app saves to your Downloads folder");
      await app.saveFile(b, id);
      return;
    }
    case "open": {
      const b = needChat(t);
      await app.openFile(b, await fileLine(app, b, t, cmd.args));
      return;
    }
    case "mark_unread": {
      const b = needChat(t);
      const id = await resolve(app, b, cmd.args);
      await be.markUnread(b, id);
      return;
    }
    case "search":
      app.open({ kind: "search", value: cmd.args });
      return;
    case "kick":
      await be.kick(await needChannel(app, t, cmd.args.channel), cmd.args.nick, cmd.args.reason);
      return;
    case "op":
      await be.setOp(needNet(t), cmd.args, true);
      return;
    case "deop":
      await be.setOp(needNet(t), cmd.args, false);
      return;
    case "buffer": {
      const b = app.order[cmd.args - 1];
      if (!b) return fail(`no buffer ${cmd.args}`);
      await app.switchTo(bufferKey(b.dto.id));
      return;
    }
    case "poll":
      await be.pollNow();
      app.info("polled");
      return;
    case "ids":
      await app.updateSettings({ show_msgids: !app.settings.show_msgids });
      return;
    case "dev": {
      if (cmd.args !== null) {
        await app.updateSettings({ dev_mode: cmd.args });
        app.info(cmd.args ? "dev mode on: /dev (or the Dev button) shows this network's IDs" : "dev mode off");
        return;
      }
      if (!app.settings.dev_mode) return fail("dev mode is off; /dev on (or Settings → Developer mode) turns it on");
      app.open({ kind: "dev", network: needNet(t) });
      return;
    }
    case "help": {
      if (cmd.args === null) {
        app.open({ kind: "help" });
        return;
      }
      const h = await be.commandHelp();
      const hit = h.find(([n]) => n === cmd.args!.replace(/^\//, "").toLowerCase());
      app.info(hit ? `usage: ${hit[1]}` : `unknown command /${cmd.args} (try /help)`);
      return;
    }
    // ----- phase R (REDESIGN §5, §6, §11; same words as the TUI) -----
    case "catch_up":
      await app.shell.showCatchUp();
      return;
    case "done": {
      if (cmd.args === null && t.buffer.kind === "status") {
        await app.shell.markAllRead();
        return;
      }
      const want = cmd.args?.toLowerCase();
      const net = want ? app.networks.find((n) => n.name.toLowerCase() === want || n.id === want)?.id : needNet(t);
      if (!net) return fail(`no network ${cmd.args}`);
      await app.shell.doneWith(net);
      return;
    }
    case "next":
      await app.shell.nextForYou();
      return;
    case "back":
      await app.shell.previousBuffer();
      return;
    case "notify": {
      const b = needChat(t);
      if (cmd.args === null) {
        const level = app.shell.notifyOf(app.view(bufferKey(b)));
        const words = { all: "all: every line", for_you: "you: only what's for you", quiet: "quiet: nothing" }[level];
        app.info(`notify ${words} (/notify all|you|quiet)`);
        return;
      }
      await app.shell.setNotify(b, cmd.args === "you" ? "for_you" : cmd.args);
      return;
    }
    case "notify_block":
      // Wake permissions are handed out only by devices with push notifications (SPEC §8.9).
      return fail("this Mac doesn't get push notifications, so nobody wakes it; block people from waking your phone in its app");
    case "hook_add": {
      // Webhooks (SPEC §8.12). The sheet shows the link with a Copy button; nothing goes to
      // the clipboard or into the buffer unasked: whoever holds the link can post here.
      const ch = hereChannel(t, "/hook add");
      const link = await be.hookAdd(ch, cmd.args);
      app.open({ kind: "hook_link", network: ch.network, channel: ch, value: cmd.args, link, flag: true });
      return;
    }
    case "hook_list": {
      const ch = hereChannel(t, "/hook");
      const hs = await be.hooks(ch);
      if (hs.length === 0) app.info("no webhooks here; /hook add <name> makes one");
      for (const h of hs) {
        const by = h.mine ? "you" : h.created_by;
        const rotated = `key rotated ${h.rotations} time${h.rotations === 1 ? "" : "s"}`;
        const link = h.link ? `  /hook link ${h.name} shows its link` : "  (its link is on the device that made it)";
        app.info(`~${h.name}  (added by ${by}; ${rotated})${link}`);
      }
      return;
    }
    case "hook_link": {
      const ch = hereChannel(t, "/hook link");
      const link = await be.hookLink(ch, cmd.args);
      app.open({ kind: "hook_link", network: ch.network, channel: ch, value: cmd.args, link, flag: false });
      return;
    }
    case "hook_remove": {
      const ch = hereChannel(t, "/hook remove");
      await be.hookRemove(ch, cmd.args);
      app.info(`webhook ~${cmd.args} removed; its link no longer works`);
      return;
    }
    case "verify":
    case "unverify": {
      const net = needNet(t);
      const m = await be.whois(net, cmd.args);
      await app.shell.setCompared(net, m, cmd.kind === "verify");
      return;
    }
    case "highlight_add": {
      const ws = await be.addHighlight(needNet(t), cmd.args);
      app.info(`highlight words: ${ws.join(", ") || "none"}`);
      return;
    }
    case "highlight_del": {
      const ws = await be.removeHighlight(needNet(t), cmd.args);
      app.info(`highlight words: ${ws.join(", ") || "none"}`);
      return;
    }
    case "highlight_list": {
      const ws = await be.highlights(needNet(t));
      app.info(ws.length ? `highlight words: ${ws.join(", ")} (they count as mentions)` : "no highlight words; /highlight add <word>");
      return;
    }
    case "privacy": {
      const value = cmd.args === "here" ? "mac" : (cmd.args ?? "server");
      app.open({ kind: "privacy", network: t.buffer.kind === "status" ? app.networks[0]?.id : t.buffer.network, value });
      return;
    }
    case "network_invite_note":
      // The dialog mints it, so the link lands on its Copy step instead of being thrown away.
      app.open({ kind: "invite", network: needNet(t), nick: cmd.args });
      return;
    case "why": {
      const b = needChat(t);
      const id = await resolve(app, b, cmd.args);
      app.requestPath(b, id);
      return;
    }
    case "follow":
    case "unfollow": {
      const b = needChat(t);
      let root: string | null = t.threadRoot ?? (app.thread && bufferKey(app.thread.buffer) === bufferKey(b) ? app.thread.root : null);
      if (cmd.args) root = threadRoot(app.view(bufferKey(b))?.lines ?? [], await resolve(app, b, cmd.args));
      if (!root) return fail(`/${cmd.kind} <msgid>, or run it in a thread`);
      await app.setFollowing(b, root, cmd.kind === "follow");
      app.info(cmd.kind === "follow" ? "following that thread: new replies show in For you and Catch-up" : "stopped following that thread");
      return;
    }
    case "quit":
      // Warns first while history for a newly linked device is still going out (issue #1).
      app.requestQuit();
      return;
  }
}

/** Toggle my reaction on a line (remove if I already reacted with that emoji). */
export async function toggleReaction(app: AppState, b: BufferRef, id: string, emoji: string): Promise<void> {
  const me = b.kind === "status" ? null : app.myNick(b.network);
  const v = app.view(bufferKey(b));
  const line = v?.lines.find((l) => l.id === id) ?? app.thread?.lines.find((l) => l.id === id);
  const already = !!me && !!line?.reactions.some((r) => r.emoji === emoji && r.nicks.includes(me));
  await app.backend.react(b, id, emoji, already);
}
