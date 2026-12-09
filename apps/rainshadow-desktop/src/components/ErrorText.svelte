<script lang="ts">
  // A friendly error sentence with the raw error behind a "Details" disclosure
  // (lib/errors.ts). Never shows raw transport strings up front.
  let {
    text,
    detail = null,
    testid = undefined,
    id = undefined,
  }: { text: string; detail?: string | null; testid?: string; id?: string } = $props();
</script>

<div class="error-text" role="alert" data-testid={testid} {id}>
  <span>{text}</span>
  {#if detail && detail !== text}
    <details class="detail">
      <summary>Details</summary>
      <code data-testid={testid ? `${testid}-detail` : undefined}>{detail}</code>
    </details>
  {/if}
</div>

<style>
  .detail {
    margin-top: 4px;
    font-size: 11.5px;
    color: var(--fg-dim);
  }
  .detail summary {
    cursor: pointer;
    user-select: none;
  }
  .detail code {
    display: block;
    margin-top: 4px;
    padding: 6px 8px;
    border-radius: 6px;
    background: var(--bg-sunken, rgba(0, 0, 0, 0.2));
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }
</style>
