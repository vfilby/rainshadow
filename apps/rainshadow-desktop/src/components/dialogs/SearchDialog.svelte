<!-- Search: ⌘F this buffer, ⌘⇧F everything (/search). Core's local history search (newest first,
     notices skipped); "all" groups results by network. There is no server search. -->
<script lang="ts">
  import { here } from "../../lib/platform";
  import { onMount } from "svelte";
  import { bufferKey, type BufferRef, type ChatLineDto } from "../../lib/api";
  import { hhmm, nickColorVar, snippet } from "../../lib/format";
  import { mdPlain } from "../../lib/markdown";
  import { errText, threadRoot } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";

  let { initial = "", scope: initialScope = "buffer" }: { initial?: string; scope?: "buffer" | "all" } = $props();
  const app = useApp();

  // svelte-ignore state_referenced_locally
  let q = $state(initial);
  // svelte-ignore state_referenced_locally
  let scope = $state<"buffer" | "all">(initialScope);
  let results = $state<ChatLineDto[] | null>(null);
  let error = $state<string | null>(null);
  const cur = $derived(app.current?.dto.id);

  async function run(e?: SubmitEvent) {
    e?.preventDefault();
    error = null;
    const query = q.trim();
    if (!query) {
      results = null;
      return;
    }
    try {
      const buffer: BufferRef | null = scope === "buffer" && cur && cur.kind !== "status" ? cur : null;
      results = await app.backend.search(query, buffer, 100);
    } catch (err) {
      error = errText(err);
    }
  }

  onMount(() => {
    if (initial) void run();
  });

  /** "all": results grouped by network, in first-hit order. */
  const groups = $derived.by(() => {
    const out: Array<{ key: string; name: string; lines: ChatLineDto[] }> = [];
    for (const l of results ?? []) {
      const key = l.buffer.kind === "status" ? "" : l.buffer.network;
      let g = out.find((x) => x.key === key);
      if (!g) out.push((g = { key, name: key ? (app.net(key)?.name ?? "network") : "status", lines: [] }));
      g.lines.push(l);
    }
    return out;
  });

  function titleOf(b: BufferRef): string {
    return app.view(bufferKey(b))?.dto.title ?? bufferKey(b);
  }

  async function open(l: ChatLineDto) {
    app.close();
    await app.switchTo(bufferKey(l.buffer));
    // In panel mode a reply isn't in the channel: open its thread and find it there.
    const inPanel = !!l.reply_to && !app.settings.threads_inline;
    if (inPanel) {
      const v = app.view(bufferKey(l.buffer));
      await app.openThread(l.buffer, v ? threadRoot(v.lines, l.reply_to!) : l.reply_to!);
    }
    setTimeout(() => {
      const scope = inPanel ? document.querySelector('[data-testid="thread-panel"]') : document;
      const el = l.id ? scope?.querySelector<HTMLElement>(`#msg-${CSS.escape(l.id)}`) : null;
      if (el) {
        el.scrollIntoView({ block: "center" });
        el.classList.add("flash");
        setTimeout(() => el.classList.remove("flash"), 1400);
      } else {
        app.toast("that message is further back; load older history to see it");
      }
    }, 60);
  }
</script>

{#snippet note()}
  {#if scope === "all"}Searched what {here()} has stored (since you joined each buffer). There is no server search.{:else}or type <code>/search &lt;text&gt;</code>{/if}
{/snippet}

{#snippet row(l: ChatLineDto)}
  <li>
    <button onclick={() => open(l)}>
      <span class="where muted">{titleOf(l.buffer)} · {new Date(l.ts_ms).toLocaleDateString()} {hhmm(l.ts_ms)}</span>
      <span><b style:color={nickColorVar(l.nick)}>{l.nick}</b> {snippet(mdPlain(l.text), 140)}</span>
    </button>
  </li>
{/snippet}

<Dialog
  title={scope === "all" ? "Search everything" : "Search this buffer"}
  onclose={() => app.close()}
  {note}
  testid="search-dialog"
  width={600}
>
  <form onsubmit={run} class="bar">
    <input class="input" placeholder="Search messages" bind:value={q} aria-label="Search text" data-testid="search-input" />
    <select class="input" bind:value={scope} aria-label="Search scope" onchange={() => run()}>
      <option value="buffer">This buffer</option>
      <option value="all">All buffers</option>
    </select>
    <button class="btn primary" type="submit">Search</button>
  </form>
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
  {#if results !== null}
    {#if results.length === 0}
      <p class="dim">No matches.</p>
    {:else}
      <div class="results" data-testid="search-results">
        {#if scope === "all"}
          {#each groups as g (g.key)}
            <h3 class="label" data-testid="search-group">{g.name}</h3>
            <ul>
              {#each g.lines as l (`${bufferKey(l.buffer)}:${l.seq}`)}{@render row(l)}{/each}
            </ul>
          {/each}
        {:else}
          <ul>
            {#each results as l (`${bufferKey(l.buffer)}:${l.seq}`)}{@render row(l)}{/each}
          </ul>
        {/if}
      </div>
    {/if}
  {/if}
</Dialog>

<style>
  .bar {
    display: flex;
    gap: 8px;
    margin-bottom: 10px;
  }
  .bar .input:first-child {
    flex: 1;
  }
  .results {
    max-height: 360px;
    overflow-y: auto;
  }
  .results ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .results h3 {
    margin: 10px 8px 4px;
  }
  .results h3:first-child {
    margin-top: 0;
  }
  .results button {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 7px 8px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    text-align: left;
  }
  .results button:hover {
    background: var(--bg-hover);
  }
  .where {
    font-size: var(--text-xs);
  }
</style>
