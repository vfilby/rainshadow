<!--
  Message text as chat markdown (lib/markdown.ts, the same rules as the TUI). Rendered with
  Svelte elements, never {@html}. Links are real anchors, with the URL after any label that
  differs from it: a click opens the link in the browser through the bridge (`open_link`,
  http(s) only); the webview itself never navigates or fetches. They're out of the Tab order
  (the list's roving tabindex, audit A4); `o` on a selected line opens its first link. `lead`
  renders at the start of the first block and `tail` at the end of the last, so markers stay
  inline with the text.
  Callers render it inside `white-space: pre-wrap`; keep this template free of stray whitespace.
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import { splitMention } from "../lib/conversation";
  import { inline as parseInline, parseMarkdown, type MdBlock, type MdSpan } from "../lib/markdown";
  import { useApp } from "../lib/state/context";

  const app = useApp();

  /** Open in the browser, never in the webview; the click is the link's, not the line's. */
  function openLink(e: MouseEvent, url: string) {
    e.preventDefault();
    e.stopPropagation();
    if (e.type === "auxclick" && e.button !== 1) return;
    void app.openLink(url);
  }

  let {
    text,
    inline = false,
    lead,
    tail,
    highlight = null,
  }: {
    text: string;
    /** One line, inline markup only (topics). */
    inline?: boolean;
    lead?: Snippet;
    tail?: Snippet;
    /** My nick: whole-word mentions of it get a lamplight mark (calm P4). */
    highlight?: string | null;
  } = $props();

  const blocks: MdBlock[] = $derived(inline ? [{ kind: "para", spans: parseInline(text.split("\n")[0] ?? "") }] : parseMarkdown(text));
</script>

{#snippet plain(t: string)}{#if highlight}{#each splitMention(t, highlight) as p, j (j)}{#if p.hit}<mark class="md-mention">{p.text}</mark>{:else}{p.text}{/if}{/each}{:else}{t}{/if}{/snippet}

{#snippet spans(ss: MdSpan[])}{#each ss as s, i (i)}{#if s.link}<a class="md-link" class:md-b={s.bold} class:md-i={s.italic} class:md-s={s.strike} class:md-code={s.code} href={s.link} title={s.link} tabindex="-1" draggable="false" onclick={(e) => openLink(e, s.link!)} onauxclick={(e) => openLink(e, s.link!)}>{s.text}</a>{#if s.text !== s.link}<span class="md-href">{` (${s.link})`}</span>{/if}{:else if s.code}<code class="md-code" class:md-b={s.bold} class:md-i={s.italic} class:md-s={s.strike}>{s.text}</code>{:else if s.bold || s.italic || s.strike}<span class:md-b={s.bold} class:md-i={s.italic} class:md-s={s.strike}>{@render plain(s.text)}</span>{:else}{@render plain(s.text)}{/if}{/each}{/snippet}

{#if inline}{@render lead?.()}{@render spans(blocks[0]?.kind === "para" ? blocks[0].spans : [])}{@render tail?.()}{:else}{#each blocks as b, i (i)}{@const last = i === blocks.length - 1}{#if b.kind === "code"}{#if i === 0}{@render lead?.()}{/if}<pre class="md-pre" data-lang={b.lang}><code>{b.text}</code></pre>{#if last}{@render tail?.()}{/if}{:else}<div class="md-block md-{b.kind}" class:md-h1={b.kind === "heading" && b.level === 1} style:--md-pad={b.kind === "bullet" || b.kind === "ordered" ? `${b.indent * 1.2 + 1.3}em` : undefined}>{#if i === 0}{@render lead?.()}{/if}{#if b.kind === "bullet"}<span class="md-mark" aria-hidden="true">{b.indent === 0 ? "•" : "◦"}</span>{:else if b.kind === "ordered"}<span class="md-mark">{b.marker}</span>{/if}{@render spans(b.spans)}{#if last}{@render tail?.()}{/if}</div>{/if}{/each}{/if}

<style>
  .md-block {
    position: relative;
    min-height: 1lh;
  }
  .md-mention {
    padding: 0 0.2em;
    border-radius: var(--radius-xs, 3px);
    background: var(--mention-soft);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--mention) 28%, transparent);
    color: var(--mention);
    font-weight: 600;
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
    cursor: pointer;
  }
  .md-link:hover {
    text-decoration-style: solid;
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
    margin: 6px 0;
    padding: 8px 12px;
    border-radius: var(--radius, 7px);
    background: color-mix(in srgb, var(--fg) 5%, transparent);
    font-family: var(--font-mono);
    font-size: 0.9em;
    white-space: pre;
    overflow-x: auto;
  }
</style>
