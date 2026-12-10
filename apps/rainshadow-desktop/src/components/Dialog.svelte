<!--
  In-window sheet (GUI.md §4: dialogs are sheets, not OS windows). Esc or the backdrop
  closes it; the footer names the equivalent slash command.

  Focus (audit A1): the sheet itself (tabindex=-1) takes focus synchronously on open, so
  nothing typed reaches the composer behind it even while the content is still loading;
  the first field takes over as soon as it exists (a MutationObserver waits for async
  content). Everything outside the sheet is `inert` while it's open, and focus returns
  to where it was on close.
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";

  let {
    title,
    onclose,
    command = null,
    width = 460,
    testid = "dialog",
    subtitle = null,
    titleTag = null,
    head,
    note,
    children,
    actions,
  }: {
    title: string;
    onclose: () => void;
    command?: string | null;
    width?: number;
    testid?: string;
    /** Quiet text after the title ("closed channel on corvidae · 4 members"). */
    subtitle?: string | null;
    /** Faint mono suffix glued to the title (a closed channel's `~tag`). */
    titleTag?: string | null;
    /** Under the title: tabs or a step bar. */
    head?: Snippet;
    /** Footer left side, instead of "or type …". */
    note?: Snippet;
    children: Snippet;
    actions?: Snippet;
  } = $props();

  let sheet: HTMLDivElement | undefined = $state();
  let backdrop: HTMLDivElement | undefined = $state();
  const titleId = `dlg-${Math.random().toString(36).slice(2, 8)}`;

  const FIELD = "[data-autofocus], input:not([type=hidden]):not([disabled]), textarea:not([readonly]), select, button.primary:not([disabled])";
  const TABBABLE =
    "a[href], button:not([disabled]), input:not([disabled]):not([type=hidden]), textarea:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex='-1'])";

  /** Make everything outside `keep` inert; returns the undo. Toasts stay live. */
  function inertOutside(keep: HTMLElement): () => void {
    const touched: HTMLElement[] = [];
    let node: HTMLElement | null = keep;
    while (node && node !== document.body) {
      const parent: HTMLElement | null = node.parentElement;
      if (!parent) break;
      for (const sib of Array.from(parent.children)) {
        if (sib === node || !(sib instanceof HTMLElement)) continue;
        if (sib.inert || sib.matches(".toasts, script, style")) continue;
        sib.inert = true;
        touched.push(sib);
      }
      node = parent;
    }
    return () => touched.forEach((el) => (el.inert = false));
  }

  $effect(() => {
    const el = sheet;
    const root = backdrop;
    if (!el || !root) return;
    const prev = document.activeElement as HTMLElement | null;
    const undoInert = inertOutside(root);
    // Synchronously: the sheet holds focus before any async content shows up.
    el.focus({ preventScroll: true });

    const focusFirst = (): boolean => {
      const first = el.querySelector<HTMLElement>("[data-autofocus]") ?? el.querySelector<HTMLElement>(FIELD);
      if (!first) return false;
      first.focus();
      return true;
    };
    let obs: MutationObserver | null = null;
    if (!focusFirst()) {
      obs = new MutationObserver(() => {
        // Only while nobody has moved focus on their own.
        if (document.activeElement !== el) return obs?.disconnect();
        if (focusFirst()) obs?.disconnect();
      });
      obs.observe(el, { childList: true, subtree: true });
    }
    return () => {
      obs?.disconnect();
      undoInert();
      if (prev && prev.isConnected) prev.focus?.({ preventScroll: true });
    };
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
      const f = [...sheet.querySelectorAll<HTMLElement>(TABBABLE)].filter((x) => x.offsetParent !== null || x === document.activeElement);
      if (f.length === 0) {
        e.preventDefault();
        return;
      }
      // Move focus ourselves: WebKit skips buttons on Tab by default, which would let
      // focus fall out of the sheet at its edges.
      e.preventDefault();
      const i = f.indexOf(document.activeElement as HTMLElement);
      const next = i < 0 ? (e.shiftKey ? f.length - 1 : 0) : (i + (e.shiftKey ? -1 : 1) + f.length) % f.length;
      f[next]!.focus();
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="backdrop" bind:this={backdrop} onclick={(e) => e.target === e.currentTarget && onclose()} {onkeydown}>
  <div
    class="sheet"
    role="dialog"
    aria-modal="true"
    aria-labelledby={titleId}
    tabindex="-1"
    style:width="{width}px"
    bind:this={sheet}
    data-testid={testid}
  >
    <header>
      <div class="titles">
        <h2 id={titleId}>{title}{#if titleTag}<span class="tag mono">{titleTag}</span>{/if}</h2>
        {#if subtitle}<span class="sub">{subtitle}</span>{/if}
      </div>
      <button class="icon-btn close" aria-label="Close" onclick={onclose}>
        <Icon name="close" />
      </button>
    </header>
    {#if head}<div class="head">{@render head()}</div>{/if}
    <div class="body">
      {@render children()}
    </div>
    {#if actions || command || note}
      <footer>
        {#if note}
          <span class="cmd">{@render note()}</span>
        {:else if command}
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
    background: var(--scrim);
    animation: fade-in var(--dur-base) var(--ease-settle);
  }
  .sheet {
    max-width: calc(100vw - 32px);
    max-height: calc(100vh - var(--titlebar-h) - 72px);
    display: flex;
    flex-direction: column;
    background: var(--bg-raised);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-xl);
    box-shadow: var(--shadow);
    animation: rise-in var(--dur-calm) var(--ease-settle);
  }
  .sheet:focus,
  .sheet:focus-visible {
    box-shadow: var(--shadow);
    border-radius: var(--radius-xl);
  }
  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 20px 16px 4px 24px;
  }
  .titles {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    column-gap: 10px;
    min-width: 0;
  }
  h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
    color: var(--fg-strong);
  }
  .tag {
    font-size: 14px;
    font-weight: 400;
    color: var(--fg-muted);
  }
  .sub {
    color: var(--fg-muted);
    font-size: var(--text-md);
  }
  .close {
    flex: none;
    width: 28px;
    height: 28px;
  }
  .head {
    padding: 4px 24px 0;
  }
  .body {
    padding: 12px 24px 10px;
    overflow-y: auto;
    scrollbar-width: thin;
    scrollbar-color: var(--border-strong) transparent;
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 24px 18px;
    border-top: 1px solid var(--border);
  }
  .cmd {
    color: var(--fg-muted);
    font-size: var(--text-sm);
  }
  .actions {
    display: flex;
    gap: 8px;
  }
</style>
