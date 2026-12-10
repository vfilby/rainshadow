<!-- First run (GUI.md §4.1): the raven on the moon, then Create a network / Join with an invite link. -->
<script lang="ts">
  import { useApp } from "../lib/state/context";
  import CreateNetworkForm from "./dialogs/CreateNetworkForm.svelte";
  import JoinNetworkForm from "./dialogs/JoinNetworkForm.svelte";
  import Mountains from "./Mountains.svelte";

  const app = useApp();
  let mode = $state<"choose" | "create" | "join">("choose");
</script>

<main class="first" data-testid="first-run" data-tauri-drag-region>
  <div class="hero">
    <Mountains size={176} />
    <h1>r a i n s h a d o w</h1>
    <p class="tag">Gather where the storm doesn't reach. Private communication sheltered from the clouds.</p>
  </div>

  <div class="card">
    {#if mode === "choose"}
      <p class="lead">End-to-end encrypted, post-quantum, IRC-style chat. The server only ever holds sealed blobs in anonymous mailboxes.</p>
      <div class="choices">
        <button class="choice" onclick={() => (mode = "create")} data-testid="choose-create">
          <span class="big">Create a network</span>
          <span class="dim">Start a new flock with a creation link from a server's owner, then invite people.</span>
        </button>
        <button class="choice" onclick={() => (mode = "join")} data-testid="choose-join">
          <span class="big">Join with an invite link</span>
          <span class="dim">Someone sent you a <code>rainshadow://</code> link.</span>
        </button>
      </div>
    {:else if mode === "create"}
      <h2>Create a network</h2>
      <CreateNetworkForm
        oncreated={(id) => {
          app.goTo({ kind: "network", network: id });
          app.toast("network created; invite people with ⌘I");
        }}
      />
      <button class="back" onclick={() => (mode = "choose")}>← back</button>
    {:else}
      <h2>Join a network</h2>
      <JoinNetworkForm />
      <button class="back" onclick={() => (mode = "choose")}>← back</button>
    {/if}
  </div>
  <p class="foot dim">Already use the TUI? Both clients share the same data directory and identity (one at a time).</p>
</main>

<style>
  .first {
    height: 100%;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: calc(var(--titlebar-h) + 40px) 24px 24px;
    background: radial-gradient(ellipse at 50% 10%, var(--sky-top), transparent 60%), var(--bg);
  }
  :global(:root[data-theme="light"]) .first {
    background: radial-gradient(ellipse at 50% 10%, #fffaf0, transparent 60%), var(--bg);
  }
  .hero {
    display: flex;
    flex-direction: column;
    align-items: center;
  }
  h1 {
    margin: 18px 0 2px;
    font-weight: 250;
    font-size: 26px;
    letter-spacing: 0.25em;
    color: var(--fg-strong);
  }
  .tag {
    margin: 0 0 24px;
    color: var(--fg-dim);
  }
  .card {
    width: 480px;
    max-width: 100%;
    padding: 22px 24px;
    border-radius: 16px;
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--shadow);
  }
  .lead {
    margin: 0 0 16px;
    color: var(--fg-dim);
    text-align: center;
  }
  .choices {
    display: grid;
    gap: 10px;
  }
  .choice {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-strong);
    background: var(--bg-sunk);
    text-align: left;
  }
  .choice:hover {
    border-color: var(--accent);
    background: var(--accent-soft);
  }
  .big {
    font-size: 14px;
    font-weight: 650;
    color: var(--fg-strong);
  }
  h2 {
    margin: 0 0 14px;
    font-size: 15px;
  }
  .back {
    margin-top: 6px;
    border: 0;
    background: none;
    color: var(--fg-dim);
    padding: 0;
  }
  .foot {
    margin-top: 18px;
    font-size: 12px;
  }
</style>
