<!--
  Getting in (REDESIGN §7, audit P3, trust P7): one smart paste field. Links say what they
  are (`/join?`, `/create?`, `/device?`), so there's one field, not three doors. A device
  link asks for no nick: the new device joins as the person who made it. A join goes on to
  "check who invited you" (the inviter's fingerprint, large, read aloud; the nick with a live
  preview), then a waiting room that names who it's waiting on. On first run it stays until
  `network_joined` and ends with the comparison. Used by FirstRun and the ⌘N / ⌘J sheets.
-->
<script lang="ts" module>
  export type GetInStep = "paste" | "join" | "create" | "device" | "recover" | "waiting" | "joined";
  export interface GetInInfo {
    host: string | null;
    nick: string;
    network: string | null;
    /** Adding this device to an identity (a device link), not joining as someone new. */
    device: boolean;
  }
</script>

<script lang="ts">
  import { here, keys } from "../../lib/platform";
  import { onMount, tick } from "svelte";
  import type { MemberDto, PendingJoinDto } from "../../lib/api";
  import * as copy from "../../lib/copy/trust";
  import { fpGroups, nickProblem, readLink, waitedFor } from "../../lib/flows";
  import { hhmm, nickColorVar } from "../../lib/format";
  import { errDetail, errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import ErrorText from "../ErrorText.svelte";
  import Icon from "../Icon.svelte";

  let {
    firstRun = false,
    initialLink = "",
    initialNick = "",
    initialName = "",
    step = $bindable("paste"),
    info = $bindable({ host: null, nick: "", network: null, device: false }),
    oncreated,
    onclose,
    prefer = "join",
  }: {
    firstRun?: boolean;
    /** Which slash form the paste step names (the ⌘N sheet says /network create). */
    prefer?: "join" | "create";
    initialLink?: string;
    initialNick?: string;
    initialName?: string;
    step?: GetInStep;
    info?: GetInInfo;
    oncreated?: (id: string) => void;
    onclose?: () => void;
  } = $props();

  const app = useApp();
  const uid = Math.random().toString(36).slice(2, 7);

  // svelte-ignore state_referenced_locally
  let text = $state(initialLink);
  // svelte-ignore state_referenced_locally
  let nick = $state(initialNick || app.networks[0]?.my_nick || "");
  // svelte-ignore state_referenced_locally
  let name = $state(initialName);
  let error = $state<string | null>(null);
  let errorDetail = $state<string | null>(null);
  let busy = $state(false);
  let showProblem = $state(false);
  let pendingJoin = $state<PendingJoinDto | null>(null);
  let joinedId = $state<string | null>(null);
  let knownNets = new Set<string>();
  let now = $state(Date.now());
  let encrypted = $state<boolean | null>(null);
  let inviter = $state<MemberDto | null>(null);
  let mismatch = $state(false);
  let heading: HTMLElement | undefined = $state();
  let adding = $state(false);
  /** Recovery (SPEC §3.3): the recovery key typed for a /recover? link; never kept. */
  let recoveryKey = $state("");

  const read = $derived(readLink(text));
  const fp = $derived(pendingJoin?.inviter_fingerprint ?? read.fingerprint);
  /** Adding a device (SPEC §3.2): the code to type on my other device, once it answered. */
  const linkCode = $derived.by(() => {
    if (!adding || !pendingJoin) return null;
    const want = pendingJoin.inviter_fingerprint.replace(/\s+/g, "");
    const p =
      app.pending.find((x) => !!pendingJoin?.id && x.id === pendingJoin.id) ??
      app.pending.find((x) => x.inviter_fingerprint.replace(/\s+/g, "") === want);
    return p?.link_code ?? null;
  });
  const nickErr = $derived(nickProblem(nick));
  const joinedNet = $derived(joinedId ? app.net(joinedId) : null);

  $effect(() => {
    const device = adding || step === "device";
    info = { host: read.host, nick: device ? "" : nick.trim(), network: joinedNet?.name ?? null, device };
  });

  // a prefilled link goes straight to its step
  // svelte-ignore state_referenced_locally
  if (initialLink && !readLink(initialLink).problem) step = readLink(initialLink).kind ?? "join";

  async function go(s: GetInStep) {
    step = s;
    error = null;
    errorDetail = null;
    await tick();
    // each step names itself to screen readers by taking focus on its heading,
    // then hands focus to its first field
    const first = heading?.parentElement?.querySelector<HTMLElement>("[data-step-focus]");
    (first ?? heading)?.focus();
  }

  // first run has no sheet to place focus: the first step's field takes it
  onMount(() => {
    if (firstRun) void tick().then(() => heading?.parentElement?.querySelector<HTMLElement>("[data-step-focus]")?.focus());
  });

  function onpaste() {
    // after the paste lands: a whole, readable link moves on by itself
    setTimeout(() => {
      if (!read.problem && read.kind) void go(read.kind);
      else showProblem = true;
    }, 0);
  }

  function next(e: SubmitEvent) {
    e.preventDefault();
    showProblem = true;
    if (read.empty) {
      error = "Paste the rainshadow:// link you were sent.";
      return;
    }
    if (read.problem || !read.kind) return;
    void go(read.kind);
  }

  async function join(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    errorDetail = null;
    if (nickErr) return (error = nickErr);
    busy = true;
    try {
      knownNets = new Set(app.networks.map((n) => n.id));
      if (firstRun) app.firstRunHold = true;
      await app.backend.joinNetwork(read.link, nick.trim());
      app.awaitingJoin = !firstRun;
      await app.refreshPending();
      pendingJoin =
        [...app.pending].reverse().find((p) => p.nick === nick.trim()) ??
        ({ id: "", server_url: read.host ?? "", inviter_fingerprint: read.fingerprint ?? "", nick: nick.trim(), since_ms: Date.now() } as PendingJoinDto);
      now = Date.now();
      await go("waiting");
    } catch (err) {
      if (firstRun && app.networks.length === 0 && app.pending.length === 0) app.firstRunHold = false;
      error = errText(err);
      errorDetail = errDetail(err);
    } finally {
      busy = false;
    }
  }

  async function addDevice(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    errorDetail = null;
    busy = true;
    try {
      knownNets = new Set(app.networks.map((n) => n.id));
      if (firstRun) app.firstRunHold = true;
      await app.backend.addDevice(read.link);
      app.awaitingJoin = !firstRun;
      await app.refreshPending();
      const want = (read.fingerprint ?? "").replace(/\s+/g, "");
      pendingJoin =
        [...app.pending].reverse().find((p) => p.inviter_fingerprint.replace(/\s+/g, "") === want) ??
        ({ id: "", server_url: read.host ?? "", inviter_fingerprint: read.fingerprint ?? "", nick: "", since_ms: Date.now() } as PendingJoinDto);
      adding = true;
      now = Date.now();
      await go("waiting");
    } catch (err) {
      if (firstRun && app.networks.length === 0 && app.pending.length === 0) app.firstRunHold = false;
      error = errText(err);
      errorDetail = errDetail(err);
    } finally {
      busy = false;
    }
  }

  async function recover(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    errorDetail = null;
    if (nickErr) return (error = nickErr);
    if (!recoveryKey.trim()) return (error = "Type your recovery key: the 32 characters you wrote down when you set it up.");
    busy = true;
    try {
      knownNets = new Set(app.networks.map((n) => n.id));
      if (firstRun) app.firstRunHold = true;
      await app.backend.recoverNetwork(read.link, recoveryKey.trim(), nick.trim());
      app.awaitingJoin = !firstRun;
      await app.refreshPending();
      pendingJoin =
        [...app.pending].reverse().find((p) => p.nick === nick.trim()) ??
        ({ id: "", server_url: read.host ?? "", inviter_fingerprint: read.fingerprint ?? "", nick: nick.trim(), since_ms: Date.now() } as PendingJoinDto);
      now = Date.now();
      await go("waiting");
    } catch (err) {
      if (firstRun && app.networks.length === 0 && app.pending.length === 0) app.firstRunHold = false;
      error = errText(err);
      errorDetail = errDetail(err);
    } finally {
      busy = false;
      recoveryKey = "";
    }
  }

  async function create(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    errorDetail = null;
    if (!name.trim()) return (error = "Give the network a name.");
    if (nickErr) return (error = nickErr);
    busy = true;
    try {
      const id = await app.backend.createNetwork(read.link, name.trim(), nick.trim());
      await app.refreshNetworks();
      await app.refreshServers();
      app.firstRunHold = false;
      oncreated?.(id);
    } catch (err) {
      error = errText(err);
      errorDetail = errDetail(err);
    } finally {
      busy = false;
    }
  }

  async function cancel() {
    if (pendingJoin?.id) {
      try {
        await app.backend.cancelJoin(pendingJoin.id);
      } catch (e) {
        app.toast(errText(e));
      }
      await app.refreshPending();
    }
    app.awaitingJoin = false;
    pendingJoin = null;
    if (firstRun) app.firstRunHold = app.networks.length === 0 && app.pending.length > 0;
    const back = adding ? "device" : "join";
    adding = false;
    await go(read.kind ? back : "paste");
  }

  function background() {
    app.awaitingJoin = true;
    if (firstRun) {
      app.firstRunHold = false;
      void app.switchTo("status");
    } else onclose?.();
  }

  // waiting: minute granularity, no ticker in a live region (audit A5)
  $effect(() => {
    if (step !== "waiting") return;
    const t = setInterval(() => (now = Date.now()), 15_000);
    return () => clearInterval(t);
  });

  // resume a join left waiting (first run, relaunch)
  $effect(() => {
    if (firstRun && step === "paste" && app.firstRunHold && app.pending.length > 0 && !pendingJoin) {
      pendingJoin = app.pending[app.pending.length - 1]!;
      nick = pendingJoin.nick;
      adding = !pendingJoin.nick; // device requests carry no nick
      info = { ...info, host: pendingJoin.server_url.replace(/^https?:\/\//, "") };
      void go("waiting");
    }
  });

  // admitted: a network we didn't have before
  $effect(() => {
    if (step !== "waiting") return;
    const fresh = app.networks.find((n) => !knownNets.has(n.id));
    if (!fresh) return;
    joinedId = fresh.id;
    if (!firstRun) return; // the sheet closes on its own (network_joined)
    if (adding) {
      // my own device added me: there's no inviter to compare with
      app.toast(`this device is on ${fresh.name} as ${fresh.my_nick}`);
      return enter();
    }
    void (async () => {
      const members = await app.backend.names({ kind: "network", network: fresh.id }).catch(() => [] as MemberDto[]);
      const want = (pendingJoin?.inviter_fingerprint ?? "").replace(/\s+/g, "");
      inviter = members.find((m) => !m.is_me && m.fingerprint.replace(/\s+/g, "") === want) ?? members.find((m) => !m.is_me && m.op) ?? null;
      await go("joined");
    })();
  });

  $effect(() => {
    if (step === "waiting" && encrypted === null)
      void app.backend
        .encryptionStatus()
        .then((s) => (encrypted = s.encrypted))
        .catch(() => (encrypted = true));
  });

  function enter() {
    const id = joinedId;
    app.firstRunHold = false;
    if (id) app.goTo({ kind: "network", network: id });
  }

  async function matches() {
    if (joinedId && inviter) {
      await app.shell.setCompared(joinedId, inviter, true);
    }
    enter();
  }

  async function leaveJoined() {
    if (!joinedId) return;
    try {
      await app.backend.leaveNetwork(joinedId);
      await app.refreshNetworks();
      joinedId = null;
      mismatch = false;
      app.firstRunHold = false;
      text = "";
      await go("paste");
    } catch (e) {
      error = errText(e);
    }
  }

  const since = $derived(pendingJoin?.since_ms || now);
  const waitCopy = $derived(adding ? copy.deviceWaiting : copy.waiting);
  const host = $derived(read.host ?? pendingJoin?.server_url.replace(/^https?:\/\//, "") ?? "the server");
</script>

<div class="getin" class:in-dialog={!firstRun} data-step={step}>
  {#if step === "paste"}
    <p class="eyebrow">Get started</p>
    <h2 tabindex="-1" bind:this={heading}>Paste the link you were sent</h2>
    <p class="lead">It works for invites and for creating a new network: rainshadow reads which one it is.</p>
    <form onsubmit={next} data-testid="link-form" novalidate>
      <label class="field" for="link-{uid}"><span>rainshadow link</span></label>
      <div class="paste" class:invalid={showProblem && !!read.problem}>
        <textarea
          id="link-{uid}"
          class="input mono"
          rows="2"
          bind:value={text}
          {onpaste}
          onkeydown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              e.currentTarget.form?.requestSubmit();
            }
          }}
          placeholder="rainshadow://…"
          spellcheck="false"
          autocomplete="off"
          aria-invalid={showProblem && !!read.problem}
          aria-describedby="link-help-{uid}"
          data-step-focus
          data-testid="link-field"
        ></textarea>
        <kbd aria-hidden="true">{keys("⌘V")}</kbd>
      </div>
      <div id="link-help-{uid}" class="help">
        {#if showProblem && read.problem}
          <span class="problem" role="alert" data-testid="link-problem">{read.problem}</span>
        {:else if read.kind === "join"}
          <span class="ok"><Icon name="check" size={14} /> An invite to a network on <b>{read.host}</b> · works once</span>
        {:else if read.kind === "create"}
          <span class="ok"><Icon name="check" size={14} /> A creation link for <b>{read.host}</b> · works once</span>
        {:else if read.kind === "device"}
          <span class="ok"><Icon name="check" size={14} /> A device link: adds {here()} to your identity on <b>{read.host}</b> · works once</span>
        {:else if read.kind === "recover"}
          <span class="ok"><Icon name="check" size={14} /> A recovery link: takes your identity on <b>{read.host}</b> back with your recovery key · works once</span>
        {:else}
          {copy.pasteHelp}
        {/if}
      </div>
      {#if error}<ErrorText text={error} testid="link-error" />{/if}
      <div class="kinds">
        <div class="kind" class:on={read.kind === "join" && !read.problem}>
          <b>{copy.linkKinds.invite.title}</b>
          <span>{copy.linkKinds.invite.body} <code>{copy.linkKinds.invite.eg}</code></span>
        </div>
        <div class="kind" class:on={read.kind === "create" && !read.problem}>
          <b>{copy.linkKinds.create.title}</b>
          <span>{copy.linkKinds.create.body} <code>{copy.linkKinds.create.eg}</code></span>
        </div>
      </div>
      <div class="more">
        <details>
          <summary><Icon name="chevron" size={14} /><b>No link yet?</b> <span>Who can give you one</span></summary>
          <p>{copy.noLinkYet}</p>
        </details>
        <details data-testid="server-explainer">
          <summary><Icon name="chevron" size={14} /><b>I run a rainshadow server</b> <span>Make a creation link for yourself</span></summary>
          <p>{copy.runServer}</p>
          <pre class="mono">{copy.serverCommand}</pre>
        </details>
      </div>
      <div class="foot">
        <span class="cmd">or type <code>{prefer === "create" ? "/network create <link> <name> [nick]" : "/network join <link> <nick>"}</code></span>
        <button class="btn primary" type="submit" data-testid="link-next">Continue</button>
      </div>
    </form>
  {:else if step === "join"}
    <p class="eyebrow">{firstRun ? "Step 2 of 3" : "Invite link"}</p>
    <h2 tabindex="-1" bind:this={heading}>Check who invited you</h2>
    <form onsubmit={join} data-testid="join-network-form" novalidate>
      <textarea class="linkbox mono" readonly rows="2" value={read.link} aria-label="Invite link" data-testid="join-link"></textarea>
      <p class="banner ok"><Icon name="check" size={14} /> <span><b>Invite link</b> to a network on <b>{read.host}</b> · works once</span></p>
      <div class="fpbox">
        <div class="fphead"><span>Your inviter's fingerprint</span><span class="aside">read it out loud</span></div>
        <div class="fp mono" data-testid="join-fp-preview">
          {#each fpGroups(read.fingerprint) as g, i (i)}<span class="g">{g}</span>{" "}{/each}
        </div>
        <p class="fpnote">{copy.checkInviter}</p>
      </div>
      <div class="nickrow">
        <label class="field">
          <span>Your nick on this network</span>
          <input
            class="input"
            bind:value={nick}
            placeholder="blackberry"
            autocomplete="off"
            spellcheck="false"
            aria-invalid={!!error && !!nickErr}
            aria-describedby="nick-help-{uid}"
            data-step-focus
            data-testid="join-nick"
          />
          <small id="nick-help-{uid}">{copy.nickHelp}</small>
        </label>
        <div class="field preview" aria-hidden="true">
          <span>How you'll appear</span>
          <div class="pv"><span class="t mono">{hhmm(now)}</span> <b style:color={nickColorVar(nick.trim() || "you")}>{nick.trim() || "you"}</b> hello, everyone</div>
        </div>
      </div>
      {#if error}<ErrorText text={error} detail={errorDetail} testid="join-error" />{/if}
      <div class="foot">
        <span class="cmd">or type <code>/network join &lt;link&gt; {nick.trim() || "<nick>"}</code></span>
        <span class="btns">
          <button class="btn ghost" type="button" onclick={() => go("paste")}>Back</button>
          <button class="btn primary" type="submit" disabled={busy} data-testid="join-submit">{busy ? "Asking…" : "Ask to join"}</button>
        </span>
      </div>
    </form>
  {:else if step === "device"}
    <p class="eyebrow">{firstRun ? "Step 2 of 3" : "Device link"}</p>
    <h2 tabindex="-1" bind:this={heading}>Add this device</h2>
    <form onsubmit={addDevice} data-testid="add-device-form" novalidate>
      <textarea class="linkbox mono" readonly rows="2" value={read.link} aria-label="Device link" data-testid="device-link"></textarea>
      <p class="banner ok"><Icon name="check" size={14} /> <span><b>Device link</b> for your identity on <b>{read.host}</b> · works once</span></p>
      <div class="fpbox">
        <div class="fphead"><span>Your other device's fingerprint</span><span class="aside">check it matches</span></div>
        <div class="fp mono" data-testid="device-fp-preview">
          {#each fpGroups(read.fingerprint) as g, i (i)}<span class="g">{g}</span>{" "}{/each}
        </div>
        <p class="fpnote">{copy.checkDevice}</p>
      </div>
      {#if error}<ErrorText text={error} detail={errorDetail} testid="device-error" />{/if}
      <div class="foot">
        <span class="cmd">or type <code>/device add &lt;link&gt;</code></span>
        <span class="btns">
          <button class="btn ghost" type="button" onclick={() => go("paste")}>Back</button>
          <button class="btn primary" type="submit" disabled={busy} data-step-focus data-testid="device-submit">{busy ? "Asking…" : "Add this device"}</button>
        </span>
      </div>
    </form>
  {:else if step === "recover"}
    <p class="eyebrow">{firstRun ? "Step 2 of 3" : "Recovery link"}</p>
    <h2 tabindex="-1" bind:this={heading}>Take your identity back</h2>
    <form onsubmit={recover} data-testid="recover-network-form" novalidate>
      <textarea class="linkbox mono" readonly rows="2" value={read.link} aria-label="Recovery link" data-testid="recover-link"></textarea>
      <p class="banner ok"><Icon name="check" size={14} /> <span><b>Recovery link</b> for an identity on <b>{read.host}</b> · works once</span></p>
      <div class="fpbox">
        <div class="fphead"><span>Who made the link</span><span class="aside">their fingerprint</span></div>
        <div class="fp mono" data-testid="recover-fp-preview">
          {#each fpGroups(read.fingerprint) as g, i (i)}<span class="g">{g}</span>{" "}{/each}
        </div>
        <p class="fpnote">Someone on the network made this for you. Only your recovery key can use it; when their device admits you, every other device you had there is removed.</p>
      </div>
      <div class="nickrow">
        <label class="field">
          <span>Your nick on this network</span>
          <input class="input" bind:value={nick} placeholder="the nick you had" autocomplete="off" spellcheck="false" aria-invalid={!!error && !!nickErr} data-step-focus data-testid="recover-nick" />
          <small>Use the nick you had; it is still yours.</small>
        </label>
        <label class="field">
          <span>Your recovery key</span>
          <input class="input mono" type="password" bind:value={recoveryKey} placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX" autocomplete="off" spellcheck="false" data-testid="recover-key" />
          <small>The 32 characters you wrote down. Typos are caught; O, I and L read as 0 and 1.</small>
        </label>
      </div>
      {#if error}<ErrorText text={error} detail={errorDetail} testid="recover-error" />{/if}
      <div class="foot">
        <span class="cmd">or type <code>/network recover &lt;link&gt; {nick.trim() || "<nick>"} --key &lt;recovery key&gt;</code></span>
        <span class="btns">
          <button class="btn ghost" type="button" onclick={() => go("paste")}>Back</button>
          <button class="btn primary" type="submit" disabled={busy} data-testid="recover-submit">{busy ? "Asking…" : "Take it back"}</button>
        </span>
      </div>
    </form>
  {:else if step === "create"}
    <p class="eyebrow">{firstRun ? "Step 2 of 3" : "Creation link"}</p>
    <h2 tabindex="-1" bind:this={heading}>Name your network</h2>
    <form onsubmit={create} data-testid="create-network-form" novalidate>
      <textarea class="linkbox mono" readonly rows="2" value={read.link} aria-label="Creation link" data-testid="creation-link"></textarea>
      <p class="banner ok"><Icon name="check" size={14} /> <span><b>Creation link</b> for a network on <b>{read.host}</b> · works once</span></p>
      <label class="field">
        <span>Network name</span>
        <input class="input" bind:value={name} placeholder="kpod" autocomplete="off" data-step-focus data-testid="network-name" />
        <small>{copy.networkNameHelp}</small>
      </label>
      <div class="nickrow">
        <label class="field">
          <span>Your nick</span>
          <input class="input" bind:value={nick} placeholder="tahlequah" autocomplete="off" spellcheck="false" data-testid="network-nick" />
          <small>{copy.nickHelp}</small>
        </label>
        <div class="field preview" aria-hidden="true">
          <span>How you'll appear</span>
          <div class="pv"><span class="t mono">{hhmm(now)}</span> <b style:color={nickColorVar(nick.trim() || "you")}>{nick.trim() || "you"}</b> welcome</div>
        </div>
      </div>
      {#if error}<ErrorText text={error} detail={errorDetail} testid="create-error" />{/if}
      <div class="foot">
        <span class="cmd">or type <code>/network create &lt;link&gt; {name.trim() || "<name>"}</code></span>
        <span class="btns">
          <button class="btn ghost" type="button" onclick={() => go("paste")}>Back</button>
          <button class="btn primary" type="submit" disabled={busy} data-testid="create-network-submit">{busy ? "Creating…" : "Create network"}</button>
        </span>
      </div>
    </form>
  {:else if step === "waiting"}
    <div data-testid="join-waiting">
      <p class="eyebrow">{firstRun ? "Step 3 of 3 · " : ""}waiting {waitedFor(now - since)}</p>
      <h2 tabindex="-1" bind:this={heading}>{waitCopy.title}</h2>
      <p class="lead">{waitCopy.lead}</p>
      <ol class="timeline">
        {#each waitCopy.steps(host) as s, i (i)}
          <li class:done={i === 0} class:now={i === 1}>
            <span class="dot" aria-hidden="true">{#if i === 0}<Icon name="check" size={12} />{/if}</span>
            <span class="what"><b>{s.title}</b><span>{s.body}</span></span>
            <span class="when mono">{i === 0 ? hhmm(since) : i === 1 ? "now" : ""}</span>
            <span class="sr-only">{i === 0 ? "done" : i === 1 ? "in progress" : "not yet"}</span>
          </li>
        {/each}
      </ol>
      {#if adding}
        <div class="fpbox big" data-testid="join-link-code">
          <div class="fphead"><span>{copy.deviceWaiting.code}</span></div>
          {#if linkCode}
            <div class="fp mono" aria-live="polite">{linkCode.slice(0, 3)} {linkCode.slice(3)}</div>
          {:else}
            <p class="small">{copy.deviceWaiting.noCode}</p>
          {/if}
        </div>
      {/if}
      <div class="fpbox">
        <div class="fphead"><span>{waitCopy.fingerprint}</span></div>
        <div class="fp mono small" data-testid="join-fp">{fpGroups(fp).join(" ")}</div>
      </div>
      {#if encrypted === false}
        <div class="meanwhile">
          <span><b>While you wait:</b> {copy.waiting.meanwhile}</span>
          <button class="btn" onclick={() => app.open({ kind: "settings", value: "encryption" })}>Set a passcode…</button>
        </div>
      {/if}
      <div class="foot">
        {#if pendingJoin?.id}
          <button class="btn ghost" onclick={cancel} data-testid="cancel-join">Cancel request</button>
        {:else}<span></span>{/if}
        <span class="btns">
          <span class="cmd">{copy.waiting.resumes}</span>
          <button class="btn primary" onclick={background} data-step-focus data-testid="wait-background">Wait in the background</button>
        </span>
      </div>
    </div>
  {:else if step === "joined"}
    {@const net = joinedNet}
    {@const who = inviter?.nick ?? "your inviter"}
    <div data-testid="joined">
      <p class="eyebrow ok-text">You're in</p>
      <h2 tabindex="-1" bind:this={heading}>Welcome to {net?.name ?? "the network"}</h2>
      <p class="lead">as <b style:color={nickColorVar(net?.my_nick ?? nick)}>{net?.my_nick ?? nick}</b>. Before you say anything, check it's really {who}'s network.</p>
      <div class="fpbox big">
        <div class="fphead"><span>{who} should read you:</span><span class="aside">compare by voice</span></div>
        <div class="fp mono" data-testid="joined-fp">
          {#each fpGroups(inviter?.fingerprint ?? fp) as g, i (i)}<span class="g">{g}</span>{" "}{/each}
        </div>
        <p class="fpnote">{copy.joined.compare(who)}</p>
        <div class="fpbtns">
          <button class="btn primary" onclick={matches} data-step-focus data-testid="fp-matches">It matches</button>
          <button class="btn" onclick={enter} data-testid="fp-later">Later</button>
          <button class="btn danger" onclick={() => (mismatch = !mismatch)} aria-expanded={mismatch}>It doesn't…</button>
        </div>
        {#if mismatch}
          <div class="mismatch" role="alert">
            <p>Don't say anything here. Someone other than {who} may have made the link. Leave {net?.name}, then tell {who} another way (by phone, in person).</p>
            <button class="btn danger" onclick={leaveJoined} data-testid="leave-joined">Leave {net?.name}</button>
          </div>
        {/if}
      </div>
      <div class="cans">
        <div><b>You can see now</b><p>{copy.joined.canSee(net?.member_count ?? 2)}</p></div>
        <div><b>You can't see</b><p>{copy.joined.cantSee}</p></div>
      </div>
      {#if error}<ErrorText text={error} />{/if}
    </div>
  {/if}
</div>

<style>
  .getin {
    display: flex;
    flex-direction: column;
  }
  .eyebrow {
    margin: 0 0 4px;
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: var(--tracking-label);
    color: var(--accent);
  }
  .ok-text {
    color: var(--sage);
  }
  h2 {
    margin: 0 0 6px;
    font-size: 22px;
    font-weight: 600;
    color: var(--fg-strong);
    border-radius: 0;
  }
  h2:focus-visible {
    box-shadow: none;
  }
  .in-dialog h2 {
    font-size: 17px;
  }
  .lead {
    margin: 0 0 16px;
    color: var(--fg-dim);
  }
  form {
    display: flex;
    flex-direction: column;
  }
  .field {
    margin-bottom: 6px;
  }
  .paste {
    position: relative;
  }
  .paste textarea {
    width: 100%;
    min-height: 64px;
    padding: 12px 56px 12px 14px;
    font-size: var(--text-sm);
    word-break: break-all;
    resize: none;
    border-radius: var(--radius-lg);
  }
  .paste.invalid textarea {
    border-color: var(--danger);
  }
  .paste kbd {
    position: absolute;
    right: 12px;
    top: 50%;
    transform: translateY(-50%);
  }
  .help {
    margin: 8px 0 16px;
    min-height: 20px;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .problem {
    color: var(--danger);
  }
  .ok {
    color: var(--fg);
  }
  .ok :global(.icon) {
    color: var(--sage);
  }
  .kinds {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }
  .kind {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 12px 14px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
    background: var(--bg-sunk);
    color: var(--fg-muted);
    font-size: var(--text-sm);
    transition: border-color var(--dur-base) var(--ease-settle);
  }
  .kind b {
    color: var(--fg);
    font-size: var(--text-md);
  }
  .kind.on {
    border-color: var(--sage);
  }
  .kind code {
    padding: 0;
    background: none;
    font-size: var(--text-xs);
  }
  .more {
    margin-top: 14px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }
  details {
    padding: 4px 0;
  }
  summary {
    min-height: 24px;
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
    color: var(--fg);
  }
  summary span {
    color: var(--fg-muted);
  }
  summary::-webkit-details-marker {
    display: none;
  }
  summary {
    list-style: none;
  }
  summary :global(.icon) {
    color: var(--fg-muted);
    transform: rotate(-90deg);
    transition: transform var(--dur-quick) var(--ease-settle);
  }
  details[open] summary :global(.icon) {
    transform: none;
  }
  details p {
    margin: 6px 0 4px 18px;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  details pre {
    margin: 6px 0 4px 18px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--bg-sunk);
    font-size: var(--text-xs);
    white-space: pre-wrap;
    user-select: text;
  }
  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 18px;
  }
  .btns {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .cmd {
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .foot .btn {
    height: 34px;
    padding: 0 16px;
  }
  .linkbox {
    width: 100%;
    padding: 10px 14px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-lg);
    background: var(--bg-sunk);
    color: var(--fg-dim);
    font-size: var(--text-xs);
    word-break: break-all;
    resize: none;
  }
  .banner {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 10px 0 14px;
    padding: 9px 12px;
    border-radius: var(--radius);
    background: var(--sage-soft);
  }
  .fpbox {
    margin-bottom: 16px;
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
    background: var(--bg-sunk);
  }
  .fphead {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    font-size: var(--text-sm);
    color: var(--fg-muted);
  }
  .aside {
    color: var(--fg-dim);
    font-weight: 600;
  }
  .fp {
    margin: 6px 0 2px;
    font-size: 17px;
    letter-spacing: 0.02em;
    color: var(--fg-strong);
    user-select: text;
  }
  .fp.small {
    font-size: 14px;
  }
  .big .fp {
    font-size: 24px;
    font-weight: 600;
    max-width: 24ch;
  }
  .g {
    white-space: nowrap;
    margin-right: 0.45em;
  }
  .fpnote {
    margin: 6px 0 0;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
  .fpbtns {
    display: flex;
    gap: 8px;
    margin-top: 12px;
  }
  .fpbtns .danger {
    margin-left: auto;
  }
  .mismatch {
    margin-top: 12px;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--danger-soft);
  }
  .mismatch p {
    margin: 0 0 8px;
  }
  .nickrow {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 14px;
  }
  .preview .pv {
    height: 30px;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 10px;
    border: 1px dashed var(--border);
    border-radius: var(--radius);
    overflow: hidden;
    white-space: nowrap;
  }
  .pv .t {
    color: var(--fg-muted);
    font-size: var(--text-xs);
  }
  .timeline {
    list-style: none;
    margin: 0 0 16px;
    padding: 0;
  }
  .timeline li {
    display: grid;
    grid-template-columns: 28px 1fr auto;
    gap: 12px;
    align-items: start;
    padding: 12px 0;
    border-bottom: 1px solid var(--border);
    color: var(--fg-muted);
  }
  .timeline li:last-child {
    border-bottom: 0;
  }
  .dot {
    width: 24px;
    height: 24px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    border: 1.5px dashed var(--border-strong);
  }
  .done .dot {
    border: 0;
    background: var(--sage);
    color: var(--bg-raised);
  }
  .now .dot {
    border: 1.5px solid var(--accent);
    background: radial-gradient(circle, var(--accent) 0 4px, transparent 5px);
  }
  .what {
    display: flex;
    flex-direction: column;
    font-size: var(--text-sm);
  }
  .what b {
    color: var(--fg-muted);
    font-size: var(--text-md);
    font-weight: 600;
  }
  .done .what b,
  .now .what b {
    color: var(--fg-strong);
  }
  .done .what,
  .now .what {
    color: var(--fg-dim);
  }
  .when {
    font-size: var(--text-xs);
    color: var(--fg-muted);
  }
  .meanwhile {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 14px;
    border-radius: var(--radius-lg);
    background: var(--rain-soft);
    font-size: var(--text-sm);
  }
  .cans {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }
  .cans > div {
    padding: 12px 14px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
  }
  .cans p {
    margin: 4px 0 0;
    color: var(--fg-dim);
    font-size: var(--text-sm);
  }
</style>
