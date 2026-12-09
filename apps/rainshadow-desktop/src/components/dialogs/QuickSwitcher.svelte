<!-- ⌘K quick switcher (GUI.md §5): fuzzy over buffers, networks and nicks (→ open query). -->
<script lang="ts">
  import { onMount } from "svelte";
  import { bufferKey, type BufferRef, type MemberDto } from "../../lib/api";
  import { fuzzyScore } from "../../lib/format";
  import { errText } from "../../lib/state/app.svelte";
  import { useApp } from "../../lib/state/context";

  const app = useApp();
  let q = $state("");
  let sel = $state(0);
  let people = $state<Array<{ network: string; netName: string; m: MemberDto }>>([]);

  onMount(async () => {
    const out: typeof people = [];
    for (const n of app.networks) {
      try {
        for (const m of await app.networkMembers(n.id)) if (!m.is_me) out.push({ network: n.id, netName: n.name, m });
      } catch {
        // ignore
      }
    }
    people = out;
  });

  interface Item {
    key: string;
    label: string;
    hint: string;
    unread: number;
    go: () => void | Promise<void>;
  }

  const items = $derived.by(() => {
    const all: Item[] = [];
    const openQueries = new Set<string>();
    for (const b of app.order) {
      const id = b.dto.id;
      const netName = id.kind === "status" ? "" : app.net(id.network)?.name ?? "";
      if (id.kind === "query") openQueries.add(`${id.network}:${b.dto.title}`);
      all.push({
        key: bufferKey(id),
        label: id.kind === "network" ? b.dto.title : b.dto.title,
        hint: id.kind === "network" ? "network" : id.kind === "query" ? `query · ${netName}` : netName,
        unread: b.dto.unread,
        go: () => app.switchTo(bufferKey(id)),
      });
    }
    all.push({ key: "status", label: "status", hint: "global notices", unread: 0, go: () => app.switchTo("status") });
    for (const p of people) {
      if (openQueries.has(`${p.network}:${p.m.nick}`)) continue;
      all.push({
        key: `p:${p.network}:${p.m.id}`,
        label: p.m.nick,
        hint: `open query · ${p.netName}`,
        unread: 0,
        go: async () => {
          const b: BufferRef = await app.backend.openQuery(p.network, p.m.nick);
          app.goTo(b);
        },
      });
    }
    if (!q.trim()) return all.slice(0, 50);
    return all
      .map((it) => ({ it, s: fuzzyScore(q, it.label) ?? (fuzzyScore(q, `${it.label} ${it.hint}`) ?? null) }))
      .filter((x) => x.s !== null)
      .sort((a, b) => b.s! - a.s!)
      .slice(0, 50)
      .map((x) => x.it);
  });

  async function choose(it: Item | undefined) {
    if (!it) return;
    app.close();
    try {
      await it.go();
    } catch (e) {
      app.toast(errText(e));
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      sel = Math.min(items.length - 1, sel + 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      sel = Math.max(0, sel - 1);
    } else if (e.key === "Enter") {
      e.preventDefault();
      void choose(items[sel]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      app.close();
    }
  }

  function focus(el: HTMLInputElement) {
    el.focus();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && app.close()}>
  <div class="box" role="dialog" aria-modal="true" aria-label="Quick switcher" data-testid="switcher">
    <input
      class="q"
      placeholder="Jump to a channel, query, network or person…"
      bind:value={q}
      oninput={() => (sel = 0)}
      {onkeydown}
      aria-controls="switcher-list"
      aria-activedescendant={items[sel] ? `sw-${sel}` : undefined}
      data-testid="switcher-input"
      {@attach focus}
    />
    <ul id="switcher-list" role="listbox">
      {#each items as it, i (it.key)}
        <li id="sw-{i}" role="option" aria-selected={i === sel} class:sel={i === sel}>
          <button tabindex="-1" onmousemove={() => (sel = i)} onclick={() => choose(it)}>
            <span class="label">{it.label}</span>
            <span class="hint">{it.hint}</span>
            {#if it.unread > 0}<span class="badge">{it.unread}</span>{/if}
          </button>
        </li>
      {:else}
        <li class="none dim">nothing matches “{q}”</li>
      {/each}
    </ul>
    <div class="foot dim"><kbd>↑</kbd><kbd>↓</kbd> move · <kbd>↩</kbd> open · <kbd>esc</kbd> close</div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding-top: calc(var(--titlebar-h) + 72px);
    background: rgba(5, 7, 16, 0.45);
  }
  .box {
    width: 560px;
    max-width: calc(100vw - 32px);
    max-height: 60vh;
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--shadow);
    overflow: hidden;
  }
  .q {
    height: 48px;
    padding: 0 16px;
    border: 0;
    border-bottom: 1px solid var(--border);
    background: transparent;
    font-size: 15px;
  }
  .q:focus-visible {
    box-shadow: none;
  }
  ul {
    margin: 0;
    padding: 6px;
    list-style: none;
    overflow-y: auto;
  }
  li button {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    text-align: left;
  }
  li.sel button {
    background: var(--accent);
    color: var(--accent-fg);
  }
  li.sel .hint {
    color: inherit;
    opacity: 0.8;
  }
  /* On the accent-filled row the normal badge (bg-active on accent) was unreadable:
     invert it so it keeps full contrast in both themes. */
  li.sel .badge {
    background: var(--accent-fg);
    color: var(--accent);
    font-weight: 700;
  }
  .label {
    font-weight: 600;
  }
  .hint {
    flex: 1;
    color: var(--fg-faint);
    font-size: 12px;
  }
  .badge {
    min-width: 18px;
    padding: 0 5px;
    border-radius: 8px;
    font-size: 10.5px;
    text-align: center;
    background: var(--bg-active);
  }
  .none {
    padding: 12px;
  }
  .foot {
    padding: 6px 12px;
    font-size: 11px;
    border-top: 1px solid var(--border);
  }
</style>
