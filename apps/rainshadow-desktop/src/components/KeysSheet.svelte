<!--
  Keys sheet (⌘/; keys P8): Mac | terminal | command, from the one table the window handler
  reads (lib/state/shell.ts KEYS), with what changed marked. Every key has a command or a
  click, so nothing is key-only.
-->
<script lang="ts">
  import { isMac, keys as platformKeys, osName } from "../lib/platform";
  import { KEYS, type KeyRow } from "../lib/state/shell";
  import { useApp } from "../lib/state/context";
  import Dialog from "./Dialog.svelte";

  const app = useApp();
  const sections = ["move around", "lines", "panels"] as const;
  const rows = (s: KeyRow["section"]) => KEYS.filter((k) => k.section === s);
  const what = (k: KeyRow) => (typeof k.what === "function" ? k.what() : k.what);
  /** Column header: "Mac" as before; the OS's name elsewhere. */
  const desktop = isMac() ? "Mac" : osName();
</script>

{#snippet keys(ks: string[], local: boolean)}
  {#each ks as k, i (i)}{#if k === "…"}<span class="ell">…</span>{:else}<kbd>{local ? platformKeys(k) : k}</kbd>{/if}{/each}
{/snippet}

<Dialog title="Keys" subtitle="The same in rainshadow for {desktop} and in the terminal." onclose={() => app.close()} width={900} testid="keys-sheet" command="/help">
  <table>
    <thead>
      <tr><th scope="col">do</th><th scope="col">{desktop}</th><th scope="col">terminal</th><th scope="col">command</th></tr>
    </thead>
    {#each sections as s (s)}
      <tbody>
        <tr class="sec"><th colspan="4" scope="rowgroup">{s}</th></tr>
        {#each rows(s) as k (k.id)}
          <tr data-testid="key-{k.id}">
            <td class="what">{what(k)}</td>
            <td>{@render keys(k.mac, true)}{#if k.change}<span class="chg {k.change}">{k.change}</span>{/if}</td>
            <td>{#if k.terminal.length}{@render keys(k.terminal, false)}{:else}<span class="none">–</span>{/if}</td>
            <td>{#each k.command as c, i (i)}<code>{c}</code>{/each}</td>
          </tr>
        {/each}
      </tbody>
    {/each}
  </table>
  <p class="note">
    Changed: <kbd>{platformKeys("⌥↑")}</kbd> <kbd>{platformKeys("⌥↓")}</kbd> used to mean "next unread" here; they now select a line in both clients, and
    <kbd>{platformKeys("⌥A")}</kbd> takes over unread. <kbd>↑</kbd> in an empty composer walks your input history; edit your last line with
    <kbd>{platformKeys("⌥↑")}</kbd> then <kbd>e</kbd>. On keyboards where <kbd>{platformKeys("alt")}</kbd> types letters, <kbd>{platformKeys("⌥A")}</kbd> types while you're writing.
  </p>
</Dialog>

<style>
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-md);
  }
  th {
    text-align: left;
    font-weight: 600;
    font-size: var(--text-sm);
    color: var(--fg-muted);
    letter-spacing: var(--tracking-label);
    padding: 4px 8px;
  }
  thead th {
    border-bottom: 1px solid var(--border);
  }
  .sec th {
    padding-top: 14px;
    color: var(--fg-muted);
  }
  td {
    padding: 6px 8px;
    border-top: 1px solid var(--border);
    vertical-align: top;
  }
  td kbd,
  td code {
    margin: 0 3px 3px 0;
    display: inline-block;
  }
  .what {
    color: var(--fg);
    width: 38%;
  }
  .ell,
  .none {
    color: var(--fg-muted);
    margin-right: 3px;
  }
  .chg {
    margin-left: 4px;
    padding: 0 5px;
    border-radius: var(--radius-xs);
    font-size: var(--text-xs);
    border: 1px solid currentColor;
  }
  .chg.new {
    color: var(--sage);
  }
  .chg.changed {
    color: var(--accent);
  }
  .note {
    margin: 14px 0 0;
    color: var(--fg-dim);
    font-size: var(--text-sm);
    line-height: 1.7;
  }
</style>
