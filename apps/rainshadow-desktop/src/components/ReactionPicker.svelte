<!-- Small reaction picker (GUI.md §3): 👍 🪶 😂 👀 ❤️ + free text. -->
<script lang="ts">
  let { onpick, onclose }: { onpick: (emoji: string) => void; onclose: () => void } = $props();

  const QUICK = ["👍", "🪶", "😂", "👀", "❤️"];
  let custom = $state("");
  let root: HTMLDivElement | undefined = $state();

  $effect(() => {
    const el = root;
    if (!el) return;
    el.querySelector<HTMLButtonElement>("button")?.focus();
    const away = (e: MouseEvent) => {
      if (!el.contains(e.target as Node)) onclose();
    };
    setTimeout(() => window.addEventListener("mousedown", away), 0);
    return () => window.removeEventListener("mousedown", away);
  });
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="picker"
  role="dialog"
  tabindex="-1"
  aria-label="Pick a reaction"
  bind:this={root}
  data-testid="reaction-picker"
  onkeydown={(e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onclose();
    }
  }}
>
  {#each QUICK as q (q)}
    <button class="emoji" aria-label="React {q}" onclick={() => onpick(q)}>{q}</button>
  {/each}
  <form
    onsubmit={(e) => {
      e.preventDefault();
      const v = custom.trim();
      if (v) onpick(v);
    }}
  >
    <input class="input" placeholder="other…" maxlength="32" aria-label="Custom reaction" bind:value={custom} />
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
    box-shadow: var(--shadow);
  }
  .emoji {
    width: 30px;
    height: 30px;
    border: 0;
    border-radius: 7px;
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
