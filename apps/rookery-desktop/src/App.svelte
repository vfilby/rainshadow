<!--
  Placeholder shell (phase G1). Proves the plumbing: backend selection, queries and the
  event stream. The frontend builder replaces this with the layout in GUI.md §3.
-->
<script lang="ts">
  import ravenUrl from "$assets/raven.svg";
  import type { Backend, BufferDto, EventDto } from "./lib/api";
  import { bufferKey } from "./lib/api";

  let { backend }: { backend: Backend } = $props();

  let bufs = $state<BufferDto[]>([]);
  let events = $state<string[]>([]);
  let version = $state("");

  $effect(() => {
    let off: (() => void) | undefined;
    (async () => {
      version = (await backend.appInfo()).version;
      bufs = await backend.buffers();
      off = await backend.onEvent((e: EventDto) => {
        events = [...events.slice(-19), e.type];
        if (e.type === "buffer_opened" || e.type === "buffer_closed") {
          backend.buffers().then((b) => (bufs = b));
        }
      });
    })();
    return () => off?.();
  });
</script>

<main data-testid="placeholder">
  <img src={ravenUrl} alt="rookery raven" width="128" height="128" />
  <h1>rookery</h1>
  <p class="dim">
    backend: <b data-testid="backend-kind">{backend.kind}</b> · v{version}
  </p>
  <section>
    <h2>buffers</h2>
    <ul>
      {#each bufs as b (bufferKey(b.id))}
        <li>{b.title}{b.invite_only ? " +i" : ""}{b.unread ? ` (${b.unread})` : ""}</li>
      {/each}
    </ul>
  </section>
  <section>
    <h2>events</h2>
    <p class="dim mono">{events.join(" · ") || "waiting…"}</p>
  </section>
</main>

<style>
  main {
    max-width: 640px;
    margin: 0 auto;
    padding: 48px 24px;
    text-align: center;
  }
  img {
    border-radius: 28px;
  }
  h1 {
    letter-spacing: 0.4em;
    font-weight: 300;
  }
  .dim {
    color: var(--fg-dim);
  }
  .mono {
    font-family: var(--font-mono);
  }
  ul {
    list-style: none;
    padding: 0;
  }
  section {
    margin-top: 24px;
  }
</style>
