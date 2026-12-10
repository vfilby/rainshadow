<!--
  Small reaction picker (GUI.md §3): 👍 🪶 😂 👀 ❤️ + free text. A toolbar: ←/→ (and Home/End)
  move between the emoji, Esc closes; the opener gets focus back (audit A12).
-->
<script lang="ts">
  let { onpick, onclose }: { onpick: (emoji: string) => void; onclose: () => void } = $props();

  const QUICK = ["👍", "🪶", "😂", "👀", "❤️"];
  const NAMES: Record<string, string> = { "👍": "thumbs up", "🪶": "feather", "😂": "laughing", "👀": "eyes", "❤️": "heart" };
  let custom = $state("");
  let root: HTMLDivElement | undefined = $state();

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
    if (e.key === "ArrowRight" && !inInput) n = Math.min(items.length - 1, i + 1);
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
      if (v) onpick(v);
    }}
  >
    <input class="input" placeholder="other…" maxlength="32" aria-label="Other reaction" tabindex="-1" bind:value={custom} />
  </form>
</div>

<style>
  .picker {
    position: absolute;
    z-index: 30;
    top: 16px;
    right: 14px;
    display: flex;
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
</style>
