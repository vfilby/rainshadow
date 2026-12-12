<!--
  First run (REDESIGN §7, audit P3): the journey on the left (paste → check → they let you
  in), so the hardest fact, that someone has to admit you, is visible before you start; one
  task on the right. Stays on screen until `network_joined` (audit F1, app.firstRunHold).
-->
<script lang="ts">
  import { keys } from "../lib/platform";
  import * as copy from "../lib/copy/trust";
  import { useApp } from "../lib/state/context";
  import GetIn, { type GetInInfo, type GetInStep } from "./dialogs/GetIn.svelte";
  import Icon from "./Icon.svelte";
  import Mountains from "./Mountains.svelte";

  const app = useApp();
  let step = $state<GetInStep>("paste");
  let info = $state<GetInInfo>({ host: null, nick: "", network: null, device: false });

  const creating = $derived(step === "create");
  const at = $derived(step === "paste" ? 0 : step === "join" || step === "create" || step === "device" ? 1 : step === "waiting" ? 2 : 3);
  const journey = $derived.by(() => {
    const j = (info.device ? copy.deviceJourney : copy.journey).map((s) => ({ ...s }));
    if (creating) {
      j[1] = { title: "Name it, pick a nick", body: "Only members ever see either." };
      j[2] = { title: "Invite people", body: "Each invite is a one-time link you send yourself." };
    }
    if (at >= 1)
      j[0]!.body = creating
        ? `A creation link for ${info.host}.`
        : info.device
          ? `A device link for ${info.host}.`
          : `An invite to a network on ${info.host}.`;
    if (at >= 2 && info.nick) j[1]!.body = `You're ${info.nick}.`;
    if (at === 2) j[2]!.body = info.device ? "Waiting for your other device." : "Waiting for your inviter's rainshadow.";
    if (at === 3) j[2]!.body = info.network ? `You're in ${info.network}.` : "You're in.";
    return j;
  });
</script>

<main class="first" data-testid="first-run" data-tauri-drag-region>
  <aside class="story">
    <div class="brand">
      <Mountains size={44} />
      <h1>rainshadow</h1>
    </div>
    <p class="headline display">{copy.welcome.headline}</p>
    <p class="intro">{copy.welcome.lead}</p>
    <ol class="journey" aria-label="How getting in works">
      {#each journey as s, i (i)}
        <li class:done={i < at} class:now={i === at} aria-current={i === at ? "step" : undefined}>
          <span class="num" aria-hidden="true">{#if i < at}<Icon name="check" size={13} />{:else}{i + 1}{/if}</span>
          <span class="txt"><b>{s.title}</b><span>{s.body}</span></span>
        </li>
      {/each}
    </ol>
    <p class="terminal">{copy.welcome.terminal}</p>
  </aside>

  <section class="card" aria-label="Get started">
    <GetIn
      firstRun
      bind:step
      bind:info
      oncreated={(id) => {
        app.goTo({ kind: "network", network: id });
        app.toast(`network created; invite people with ${keys("⌘I")}`);
      }}
    />
  </section>
</main>

<style>
  .first {
    height: 100%;
    overflow-y: auto;
    display: grid;
    grid-template-columns: minmax(260px, 340px) minmax(0, 620px);
    justify-content: center;
    align-items: center;
    column-gap: clamp(32px, 6vw, 72px);
    padding: calc(var(--titlebar-h) + 40px) 40px 32px;
    background: radial-gradient(ellipse at 20% 0%, var(--sky-top), transparent 65%), var(--bg);
  }
  :global(:root[data-theme="light"]) .first {
    background: radial-gradient(ellipse at 20% 0%, #fffaf0, transparent 65%), var(--bg);
  }
  @media (prefers-color-scheme: light) {
    :global(:root:not([data-theme="dark"])) .first {
      background: radial-gradient(ellipse at 20% 0%, #fffaf0, transparent 65%), var(--bg);
    }
  }
  .story {
    align-self: stretch;
    display: flex;
    flex-direction: column;
    padding-top: 12px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  h1 {
    margin: 0;
    font-size: 18px;
    font-weight: 600;
    letter-spacing: 0.01em;
    color: var(--fg-strong);
  }
  .headline {
    margin: 28px 0 10px;
    font-size: var(--text-display);
    line-height: 1.25;
    color: var(--fg-strong);
  }
  .intro {
    margin: 0 0 36px;
    color: var(--fg-dim);
  }
  .journey {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .journey li {
    position: relative;
    display: flex;
    gap: 14px;
    padding-bottom: 22px;
  }
  .journey li:not(:last-child)::before {
    content: "";
    position: absolute;
    left: 13px;
    top: 30px;
    bottom: 2px;
    width: 1.5px;
    background: var(--border-strong);
  }
  .journey li.done:not(:last-child)::before {
    background: var(--sage);
  }
  .num {
    flex: none;
    width: 28px;
    height: 28px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    border: 1.5px solid var(--border-strong);
    color: var(--fg-muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }
  .done .num {
    border-color: var(--sage);
    background: var(--sage);
    color: var(--bg);
  }
  .now .num {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--accent-fg);
    font-weight: 600;
  }
  .txt {
    display: flex;
    flex-direction: column;
    padding-top: 3px;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .txt b {
    color: var(--fg-dim);
    font-size: var(--text-md);
    font-weight: 600;
  }
  .now .txt b,
  .done .txt b {
    color: var(--fg-strong);
  }
  .terminal {
    margin: auto 0 0;
    padding-top: 24px;
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .card {
    padding: 30px 32px 26px;
    border-radius: var(--radius-xl);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--shadow);
  }
  @media (max-width: 860px) {
    .first {
      grid-template-columns: minmax(0, 620px);
      align-items: start;
      row-gap: 24px;
      padding: calc(var(--titlebar-h) + 24px) 20px 24px;
    }
    .headline {
      margin-top: 16px;
    }
    .intro {
      margin-bottom: 16px;
    }
    .journey {
      display: flex;
      gap: 14px;
    }
    .journey li {
      flex: 1;
      padding-bottom: 0;
    }
    .journey li::before {
      display: none;
    }
    .terminal {
      display: none;
    }
  }
</style>
