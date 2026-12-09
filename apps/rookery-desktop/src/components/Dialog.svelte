<!--
  In-window sheet (GUI.md §4: dialogs are sheets, not OS windows). Esc or the backdrop
  closes it; focus moves to the first field; the footer names the equivalent slash command.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    title,
    onclose,
    command = null,
    width = 460,
    testid = "dialog",
    children,
    actions,
  }: {
    title: string;
    onclose: () => void;
    command?: string | null;
    width?: number;
    testid?: string;
    children: Snippet;
    actions?: Snippet;
  } = $props();

  let sheet: HTMLDivElement | undefined = $state();
  const titleId = `dlg-${Math.random().toString(36).slice(2, 8)}`;

  $effect(() => {
    const el = sheet;
    if (!el) return;
    const prev = document.activeElement as HTMLElement | null;
    queueMicrotask(() => {
      const first = el.querySelector<HTMLElement>("[data-autofocus], input:not([type=hidden]):not([disabled]), textarea, select, button.primary");
      first?.focus();
    });
    return () => prev?.focus?.();
  });

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.stopPropagation();
      e.preventDefault();
      onclose();
      return;
    }
    // keep Tab inside the sheet
    if (e.key === "Tab" && sheet) {
      const f = [...sheet.querySelectorAll<HTMLElement>("button, input, textarea, select, [tabindex]:not([tabindex='-1'])")].filter(
        (x) => !x.hasAttribute("disabled"),
      );
      if (f.length === 0) return;
      const first = f[0]!;
      const last = f[f.length - 1]!;
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && onclose()} {onkeydown}>
  <div
    class="sheet"
    role="dialog"
    aria-modal="true"
    aria-labelledby={titleId}
    style:width="{width}px"
    bind:this={sheet}
    data-testid={testid}
  >
    <header>
      <h2 id={titleId}>{title}</h2>
      <button class="icon-btn" aria-label="Close" onclick={onclose}>✕</button>
    </header>
    <div class="body">
      {@render children()}
    </div>
    {#if actions || command}
      <footer>
        {#if command}
          <span class="cmd">or type <code>{command}</code></span>
        {:else}
          <span></span>
        {/if}
        <div class="actions">
          {#if actions}{@render actions()}{/if}
        </div>
      </footer>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding-top: calc(var(--titlebar-h) + 48px);
    background: rgba(5, 7, 16, 0.55);
    backdrop-filter: blur(2px);
    animation: fade 0.12s ease-out;
  }
  .sheet {
    max-width: calc(100vw - 32px);
    max-height: calc(100vh - 96px);
    display: flex;
    flex-direction: column;
    background: var(--bg-raised);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow);
    animation: drop 0.16s cubic-bezier(0.2, 0.9, 0.3, 1.2);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 16px 4px 20px;
  }
  h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 650;
    color: var(--fg-strong);
  }
  .body {
    padding: 10px 20px 6px;
    overflow-y: auto;
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 20px 16px;
    border-top: 1px solid var(--border);
  }
  .cmd {
    color: var(--fg-faint);
    font-size: 12px;
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
  @keyframes drop {
    from {
      opacity: 0;
      transform: translateY(-8px) scale(0.98);
    }
  }
</style>
