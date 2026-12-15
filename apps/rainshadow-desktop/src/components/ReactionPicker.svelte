<!--
  Small reaction picker (GUI.md §3): 👍 🌊 😂 👀 ❤️ + a field for any other. Typing a name in
  the field ("cat", "tada") suggests emoji (lib/emoji.ts): click one, or ↓ then ←/→ to it,
  or ↩ for the first; an emoji typed or pasted as is goes through unchanged. A toolbar: ←/→
  (and Home/End) move between the emoji, Esc closes; the opener gets focus back (audit A12).
-->
<script lang="ts">
  import { searchEmoji } from "../lib/emoji";

  let { onpick, onclose }: { onpick: (emoji: string) => void; onclose: () => void } = $props();

  const QUICK = ["👍", "🌊", "😂", "👀", "❤️"];
  const NAMES: Record<string, string> = { "👍": "thumbs up", "🌊": "wave", "😂": "laughing", "👀": "eyes", "❤️": "heart" };
  let custom = $state("");
  let root: HTMLDivElement | undefined = $state();
  /** Names only: an emoji (or anything else) typed into the field is used as is. */
  const hits = $derived(/^[a-z0-9_+\-: ]+$/i.test(custom.trim()) ? searchEmoji(custom.replace(/:/g, ""), 6) : []);

  $effect(() => {
    const el = root;
    if (!el) return;
    el.querySelector<HTMLButtonElement>("button")?.focus();
    const away = (e: MouseEvent) => {
      if (!el.contains(e.target as Node)) onclose();
    };
    const t = setTimeout(() => window.addEventListener("mousedown", away), 0);
    return () => {
      clearTimeout(t);
      window.removeEventListener("mousedown", away);
    };
  });

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
      return;
    }
    const items = [...(root?.querySelectorAll<HTMLElement>(".emoji, .input") ?? [])];
    const i = items.indexOf(document.activeElement as HTMLElement);
    if (i < 0) return;
    const inInput = items[i]!.tagName === "INPUT";
    let n = -1;
    if (e.key === "ArrowDown" && inInput && hits.length > 0) n = i + 1; // the first suggestion
    else if (e.key === "ArrowUp" && !inInput && i > QUICK.length) n = QUICK.length; // back to the field
    else if (e.key === "ArrowRight" && !inInput) n = Math.min(items.length - 1, i + 1);
    else if (e.key === "ArrowLeft" && (!inInput || (items[i] as HTMLInputElement).selectionStart === 0)) n = Math.max(0, i - 1);
    else if (e.key === "Home" && !inInput) n = 0;
    else if (e.key === "End" && !inInput) n = items.length - 1;
    // keys inside the picker never reach the message list's select mode
    e.stopPropagation();
    if (n >= 0) {
      e.preventDefault();
      items[n]!.focus();
    }
  }
</script>

<!-- svelte-ignore a11y_interactive_supports_focus -->
<div class="picker" role="toolbar" aria-label="Pick a reaction" bind:this={root} data-testid="reaction-picker" {onkeydown}>
  {#each QUICK as q, i (q)}
    <button class="emoji" tabindex={i === 0 ? 0 : -1} aria-label="React {NAMES[q] ?? q}" onclick={() => onpick(q)}>{q}</button>
  {/each}
  <form
    onsubmit={(e) => {
      e.preventDefault();
      const v = custom.trim();
      if (hits.length > 0) onpick(hits[0]!.emoji);
      else if (v) onpick(v);
    }}
  >
    <input
      class="input"
      placeholder="other…"
      maxlength="32"
      aria-label="Other reaction, by name"
      aria-describedby={hits.length > 0 ? "reaction-suggest" : undefined}
      tabindex="-1"
      autocomplete="off"
      bind:value={custom}
    />
  </form>
  {#if hits.length > 0}
    <div class="suggest" id="reaction-suggest" data-testid="reaction-suggest">
      {#each hits as hit (hit.emoji)}
        <button class="emoji" tabindex="-1" title=":{hit.name}:" aria-label="React {hit.name.replace(/_/g, " ")}" onclick={() => onpick(hit.emoji)}>{hit.emoji}</button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .picker {
    position: absolute;
    z-index: 30;
    top: 16px;
    right: 14px;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    padding: 5px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--elev-2, var(--shadow));
    font-style: normal;
  }
  .emoji {
    width: 30px;
    height: 30px;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    font-size: 17px;
  }
  .emoji:hover {
    background: var(--bg-hover);
  }
  .input {
    width: 76px;
    height: 28px;
    margin-left: 4px;
  }
  /* a second row under the quick five while a name is being typed */
  .suggest {
    flex-basis: 100%;
    display: flex;
    gap: 2px;
    margin-top: 3px;
    padding-top: 4px;
    border-top: 1px solid var(--border);
  }
  .suggest .emoji:first-child {
    background: var(--accent-soft);
  }
  .suggest .emoji:hover {
    background: var(--bg-hover);
  }
</style>
