<!-- Sheet tabs (Details, What the server sees): an ARIA tablist; ←/→/Home/End move and select.
     The parent renders the panel with `role="tabpanel"` and `aria-labelledby={tabId(id)}`. -->
<script lang="ts">
  let {
    tabs,
    value = $bindable(),
    prefix,
    label,
  }: { tabs: Array<{ id: string; label: string }>; value: string; prefix: string; label: string } = $props();

  let list: HTMLDivElement | undefined = $state();

  function onkeydown(e: KeyboardEvent) {
    const i = tabs.findIndex((t) => t.id === value);
    let j = -1;
    if (e.key === "ArrowRight") j = (i + 1) % tabs.length;
    else if (e.key === "ArrowLeft") j = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") j = 0;
    else if (e.key === "End") j = tabs.length - 1;
    if (j < 0) return;
    e.preventDefault();
    value = tabs[j]!.id;
    list?.querySelector<HTMLElement>(`#${prefix}-tab-${tabs[j]!.id}`)?.focus();
  }
</script>

<div class="tabs" role="tablist" aria-label={label} bind:this={list} tabindex="-1" {onkeydown}>
  {#each tabs as t (t.id)}
    <button
      id="{prefix}-tab-{t.id}"
      role="tab"
      type="button"
      aria-selected={value === t.id}
      aria-controls="{prefix}-panel-{t.id}"
      tabindex={value === t.id ? 0 : -1}
      data-autofocus={value === t.id ? "" : undefined}
      class:on={value === t.id}
      onclick={() => (value = t.id)}
      data-testid="tab-{t.id}">{t.label}</button
    >
  {/each}
</div>

<style>
  .tabs {
    display: flex;
    gap: 22px;
    border-bottom: 1px solid var(--border);
  }
  button {
    position: relative;
    min-height: 34px;
    padding: 6px 0 8px;
    border: 0;
    border-radius: 0;
    background: none;
    color: var(--fg-muted);
    font-size: 14px;
  }
  button:hover {
    color: var(--fg);
  }
  button.on {
    color: var(--fg-strong);
    font-weight: 600;
  }
  button.on::after {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    bottom: -1px;
    height: 2px;
    border-radius: 1px;
    background: var(--accent);
  }
  button:focus-visible {
    box-shadow: none;
    outline: 2px solid var(--accent);
    outline-offset: 2px;
    border-radius: var(--radius-xs);
  }
</style>
