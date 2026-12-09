<!-- Search (⌘F / /search): core's local history search (newest first, notices skipped). -->
<script lang="ts">
  import { onMount } from "svelte";
  import { bufferKey, type BufferRef, type ChatLineDto } from "../../lib/api";
  import { hhmm, nickColorVar, snippet } from "../../lib/format";
  import { mdPlain } from "../../lib/markdown";
  import { errText, threadRoot } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";
  import Dialog from "../Dialog.svelte";

  let { initial = "" }: { initial?: string } = $props();
  const app = useApp();

  // svelte-ignore state_referenced_locally
  let q = $state(initial);
  let scope = $state<"buffer" | "all">("buffer");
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

<Dialog title="Search" onclose={() => app.close()} command="/search <text>" testid="search-dialog" width={600}>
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
      <ul class="results" data-testid="search-results">
        {#each results as l (`${bufferKey(l.buffer)}:${l.seq}`)}
          <li>
            <button onclick={() => open(l)}>
              <span class="where dim">{titleOf(l.buffer)} · {new Date(l.ts_ms).toLocaleDateString()} {hhmm(l.ts_ms)}</span>
              <span><b style:color={nickColorVar(l.nick)}>{l.nick}</b> {snippet(mdPlain(l.text), 140)}</span>
            </button>
          </li>
        {/each}
      </ul>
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
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 360px;
    overflow-y: auto;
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
    font-size: 11px;
  }
</style>
