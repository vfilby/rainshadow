<!--
  Message text as chat markdown (lib/markdown.ts, the same rules as the TUI). Rendered with
  Svelte elements, never {@html}. Links show as text, with the URL after any label that
  differs from it, and are never opened or fetched. `lead` renders at the start of the first
  block and `tail` at the end of the last, so markers stay inline with the text.
  Callers render it inside `white-space: pre-wrap`; keep this template free of stray whitespace.
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import { inline as parseInline, parseMarkdown, type MdBlock, type MdSpan } from "../lib/markdown";

  let {
    text,
    inline = false,
    lead,
    tail,
  }: {
    text: string;
    /** One line, inline markup only (topics). */
    inline?: boolean;
    lead?: Snippet;
    tail?: Snippet;
  } = $props();

  const blocks: MdBlock[] = $derived(inline ? [{ kind: "para", spans: parseInline(text.split("\n")[0] ?? "") }] : parseMarkdown(text));
</script>

{#snippet spans(ss: MdSpan[])}{#each ss as s, i (i)}{#if s.link}<span class="md-link" class:md-b={s.bold} class:md-i={s.italic} class:md-s={s.strike} class:md-code={s.code} title="{s.link} · links are not opened or fetched">{s.text}</span>{#if s.text !== s.link}<span class="md-href">{` (${s.link})`}</span>{/if}{:else if s.code}<code class="md-code" class:md-b={s.bold} class:md-i={s.italic} class:md-s={s.strike}>{s.text}</code>{:else if s.bold || s.italic || s.strike}<span class:md-b={s.bold} class:md-i={s.italic} class:md-s={s.strike}>{s.text}</span>{:else}{s.text}{/if}{/each}{/snippet}

{#if inline}{@render lead?.()}{@render spans(blocks[0]?.kind === "para" ? blocks[0].spans : [])}{@render tail?.()}{:else}{#each blocks as b, i (i)}{@const last = i === blocks.length - 1}{#if b.kind === "code"}{#if i === 0}{@render lead?.()}{/if}<pre class="md-pre" data-lang={b.lang}><code>{b.text}</code></pre>{#if last}{@render tail?.()}{/if}{:else}<div class="md-block md-{b.kind}" class:md-h1={b.kind === "heading" && b.level === 1} style:--md-pad={b.kind === "bullet" || b.kind === "ordered" ? `${b.indent * 1.2 + 1.3}em` : undefined}>{#if i === 0}{@render lead?.()}{/if}{#if b.kind === "bullet"}<span class="md-mark" aria-hidden="true">{b.indent === 0 ? "•" : "◦"}</span>{:else if b.kind === "ordered"}<span class="md-mark">{b.marker}</span>{/if}{@render spans(b.spans)}{#if last}{@render tail?.()}{/if}</div>{/if}{/each}{/if}

<style>
  .md-block {
    position: relative;
    min-height: 1lh;
  }
  .md-b {
    font-weight: 700;
  }
  .md-i {
    font-style: italic;
  }
  .md-s {
    text-decoration: line-through;
  }
  .md-code {
    font-family: var(--font-mono);
    font-size: 0.92em;
    padding: 0 0.3em;
    border-radius: 4px;
    background: var(--bg-sunk);
    border: 1px solid var(--border);
  }
  .md-link {
    color: var(--accent);
    text-decoration: underline dotted;
  }
  .md-href {
    color: var(--fg-faint);
    font-size: 0.9em;
  }
  .md-heading {
    font-weight: 700;
    color: var(--fg-strong);
  }
  .md-h1 {
    font-size: 1.15em;
  }
  .md-quote {
    padding-left: 0.7em;
    border-left: 3px solid var(--border-strong);
    color: var(--fg-dim);
  }
  /* List items: text indented by --md-pad, the mark hanging in that padding. */
  .md-bullet,
  .md-ordered {
    padding-left: var(--md-pad);
  }
  .md-mark {
    position: absolute;
    left: var(--md-pad);
    transform: translateX(-100%);
    padding-right: 0.35em;
    color: var(--fg-faint);
    font-variant-numeric: tabular-nums;
  }
  .md-pre {
    margin: 2px 0;
    padding: 4px 8px;
    border-radius: 6px;
    background: var(--bg-sunk);
    border: 1px solid var(--border);
    font-family: var(--font-mono);
    font-size: 0.92em;
    white-space: pre;
    overflow-x: auto;
  }
</style>
