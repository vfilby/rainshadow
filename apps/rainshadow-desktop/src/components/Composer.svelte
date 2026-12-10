<!--
  Composer (GUI.md §3): ↩ sends, ⇧↩ newline. `/` opens command autocomplete; Tab completes
  nicks (and #channels after `#`); ↑ in an empty composer edits my last message; ↑/↓ walk
  input history otherwise. Pasting an invite link into a channel shows a join hint and is
  never sent by accident. Usage errors show inline under the composer.
-->
<script lang="ts">
  import { bufferKey, type BufferRef } from "../lib/api";
  import { submit } from "../lib/dispatch";
  import { cleanLink, hasInviteLink, isCreationLink } from "../lib/format";
  import { errText } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";

  let {
    buffer,
    threadRoot = null,
    main = false,
    placeholder = "",
  }: { buffer: BufferRef; threadRoot?: string | null; main?: boolean; placeholder?: string } = $props();

  const app = useApp();

  // Input history is shared by all composers (like a shell).
  const history: string[] = (globalThis as { __rkHist?: string[] }).__rkHist ??= [];

  let text = $state("");
  let error = $state<string | null>(null);
  let busy = $state(false);
  let editing = $state<{ id: string; original: string } | null>(null);
  let linkHint = $state(false);
  let histPos = -1;
  let stash = "";
  let ta: HTMLTextAreaElement | undefined = $state();

  let help = $state<Array<[string, string]>>([]);
  let acIndex = $state(0);
  let tabState: { base: string; start: number; options: string[]; i: number } | null = null;

  const nick = $derived(buffer.kind === "status" ? null : app.myNick(buffer.network));
  const net = $derived(buffer.kind === "status" ? null : buffer.network);

  const ac = $derived.by(() => {
    const m = /^\/(\S*)$/.exec(text);
    if (!m || editing) return [];
    const q = m[1]!.toLowerCase();
    return help.filter(([n]) => n.startsWith(q)).slice(0, 8);
  });

  $effect(() => {
    void app.backend.commandHelp().then((h) => (help = h)).catch(() => {});
  });

  // Main composer: focus on buffer switch; consume composer requests. Never take focus from
  // an open dialog: buffer state refreshing behind the ⌘K palette (it loads members and the
  // directory) would otherwise move typing out of it.
  $effect(() => {
    if (!main) return;
    void bufferKey(buffer);
    queueMicrotask(() => {
      if (!app.dialog) ta?.focus();
    });
  });
  $effect(() => {
    const r = app.composerRequest;
    if (!main || !r) return;
    if (r.edit) {
      editing = { id: r.edit.id, original: r.edit.text };
      text = r.edit.text;
    } else if (r.text !== undefined) {
      text = r.text;
    }
    queueMicrotask(() => {
      ta?.focus();
      ta?.setSelectionRange(text.length, text.length);
      autosize();
    });
  });
  // Thread composer: focus when the thread opens.
  $effect(() => {
    if (main || !threadRoot) return;
    queueMicrotask(() => ta?.focus());
  });

  function autosize() {
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = `${Math.min(ta.scrollHeight, 160)}px`;
  }

  function reset() {
    text = "";
    editing = null;
    linkHint = false;
    histPos = -1;
    queueMicrotask(autosize);
  }

  async function send(force = false) {
    const input = text.trim();
    if (!input || busy) return;
    error = null;
    if (editing) {
      busy = true;
      try {
        if (input !== editing.original) await app.backend.edit(buffer, editing.id, input);
        reset();
      } catch (e) {
        error = errText(e);
      } finally {
        busy = false;
      }
      return;
    }
    if (!force && !input.startsWith("/") && hasInviteLink(input) && (buffer.kind === "channel" || buffer.kind === "query")) {
      linkHint = true;
      return;
    }
    busy = true;
    const err = await submit(app, input, { buffer, threadRoot });
    busy = false;
    if (err) {
      error = err;
      return;
    }
    if (history[history.length - 1] !== input) history.push(input);
    if (history.length > 200) history.shift();
    reset();
  }

  function completeTab(backward: boolean) {
    const el = ta;
    if (!el) return;
    const caret = el.selectionStart ?? text.length;
    if (!tabState) {
      const before = text.slice(0, caret);
      const m = /(\S*)$/.exec(before)!;
      const word = m[1]!;
      const start = caret - word.length;
      let options: string[] = [];
      if (word.startsWith("#")) {
        options = net
          ? app.channelsOf(net).map((b) => b.dto.title).filter((c) => c.toLowerCase().startsWith(word.toLowerCase()))
          : [];
      } else {
        const ms = app.members[bufferKey(buffer)] ?? (net ? app.members[bufferKey({ kind: "network", network: net })] : undefined) ?? [];
        options = ms.map((x) => x.nick).filter((n) => n !== nick && n.toLowerCase().startsWith(word.toLowerCase()));
        options.sort((a, b) => a.localeCompare(b));
      }
      if (options.length === 0) return;
      tabState = { base: text, start, options, i: backward ? options.length - 1 : 0 };
    } else {
      const n = tabState.options.length;
      tabState.i = (tabState.i + (backward ? -1 : 1) + n) % n;
    }
    const opt = tabState.options[tabState.i]!;
    const isNickAtStart = tabState.start === 0 && !opt.startsWith("#");
    const insert = isNickAtStart ? `${opt}: ` : `${opt} `;
    const wordEnd = tabState.base.slice(tabState.start).search(/\s|$/);
    const after = tabState.base.slice(tabState.start + (wordEnd < 0 ? 0 : wordEnd)).replace(/^\s/, "");
    text = tabState.base.slice(0, tabState.start) + insert + after;
    const pos = tabState.start + insert.length;
    queueMicrotask(() => el.setSelectionRange(pos, pos));
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== "Tab") tabState = null;
    // command autocomplete popup
    if (ac.length > 0) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        acIndex = (acIndex + (e.key === "ArrowDown" ? 1 : -1) + ac.length) % ac.length;
        return;
      }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey && /^\/\S*$/.test(text) && !help.some(([n]) => `/${n}` === text))) {
        e.preventDefault();
        const pick = ac[Math.min(acIndex, ac.length - 1)];
        if (pick) text = `/${pick[0]} `;
        acIndex = 0;
        return;
      }
    }
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      void send();
      return;
    }
    if (e.key === "Tab") {
      e.preventDefault();
      completeTab(e.shiftKey);
      return;
    }
    if (e.key === "Escape") {
      if (editing) {
        e.preventDefault();
        e.stopPropagation();
        reset();
        return;
      }
      if (error || linkHint) {
        e.stopPropagation();
        error = null;
        linkHint = false;
        return;
      }
      return;
    }
    if (e.key === "ArrowUp" && !e.altKey && !e.metaKey) {
      if (text === "" && !editing && histPos < 0) {
        const last = app.lastMine(bufferKey(buffer));
        if (last?.id) {
          e.preventDefault();
          editing = { id: last.id, original: last.text };
          text = last.text;
          queueMicrotask(autosize);
          return;
        }
      }
      const caretAtStart = (ta?.selectionStart ?? 0) === 0 || !text.includes("\n");
      if (caretAtStart && history.length > 0 && !editing) {
        e.preventDefault();
        if (histPos < 0) {
          stash = text;
          histPos = history.length;
        }
        histPos = Math.max(0, histPos - 1);
        text = history[histPos]!;
      }
      return;
    }
    if (e.key === "ArrowDown" && !e.altKey && !e.metaKey && histPos >= 0) {
      e.preventDefault();
      histPos++;
      if (histPos >= history.length) {
        histPos = -1;
        text = stash;
      } else {
        text = history[histPos]!;
      }
    }
  }

  function onpaste(e: ClipboardEvent) {
    const t = e.clipboardData?.getData("text") ?? "";
    if (hasInviteLink(t) && buffer.kind !== "status") {
      linkHint = true;
    }
  }

  function joinFromHint() {
    const link = cleanLink(text);
    linkHint = false;
    text = "";
    if (isCreationLink(link)) app.open({ kind: "create_network", link });
    else app.open({ kind: "join_network", value: link });
  }
</script>

<div class="composer" class:thread={!main}>
  {#if ac.length > 0}
    <ul class="ac" role="listbox" aria-label="Commands" data-testid="command-ac">
      {#each ac as [name, usage], i (name)}
        <li role="option" aria-selected={i === acIndex} class:sel={i === acIndex}>
          <button
            tabindex="-1"
            onmousedown={(e) => {
              e.preventDefault();
              text = `/${name} `;
              ta?.focus();
            }}
          >
            <b>/{name}</b> <span class="dim">{usage}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}

  {#if linkHint}
    <div class="hint" role="alert" data-testid="invite-hint">
      {#if isCreationLink(text)}
        <span>This is a creation link. Create a network with it instead of posting it here?</span>
      {:else}
        <span>This is an invite link. Join that network instead of posting it here?</span>
      {/if}
      <span class="hint-actions">
        <button class="btn primary" onclick={joinFromHint}>{isCreationLink(text) ? "Create network…" : "Join network…"}</button>
        <button class="btn ghost" onclick={() => { linkHint = false; void send(true); }}>Send anyway</button>
      </span>
    </div>
  {/if}

  {#if editing}
    <div class="editing-chip">
      editing message · <kbd>↩</kbd> save · <kbd>esc</kbd> cancel
    </div>
  {/if}

  <div class="box" class:err={!!error}>
    {#if nick && main}<span class="prompt mono" aria-hidden="true">[{nick}]</span>{/if}
    <textarea
      bind:this={ta}
      bind:value={text}
      rows="1"
      {placeholder}
      aria-label={main ? "Message" : "Reply in thread"}
      aria-describedby={error ? "composer-error" : undefined}
      data-testid={main ? "composer" : "thread-composer"}
      spellcheck="true"
      {onkeydown}
      {onpaste}
      oninput={() => {
        autosize();
        if (!hasInviteLink(text)) linkHint = false;
        acIndex = 0;
      }}
    ></textarea>
  </div>
  {#if error}
    <div class="error-text err-line" id="composer-error" role="alert" data-testid="composer-error">{error}</div>
  {/if}
</div>

<style>
  .composer {
    position: relative;
    padding: 6px 14px 12px;
    background: var(--bg-chat);
  }
  .composer.thread {
    padding: 8px 10px 10px;
    border-top: 1px solid var(--border);
  }
  .box {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 7px 10px;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
  }
  .box:focus-within {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--accent-soft);
  }
  .box.err {
    border-color: var(--danger);
  }
  .prompt {
    padding-top: 1px;
    color: var(--accent);
    font-size: 12px;
    white-space: nowrap;
  }
  textarea {
    flex: 1;
    min-height: 20px;
    max-height: 160px;
    padding: 0;
    border: 0;
    background: transparent;
    resize: none;
    font-family: var(--font-msg);
    line-height: 20px;
  }
  textarea:focus-visible {
    box-shadow: none;
  }
  .err-line {
    margin: 4px 4px 0;
  }
  .ac {
    position: absolute;
    left: 14px;
    right: 14px;
    bottom: calc(100% - 4px);
    z-index: 10;
    margin: 0;
    padding: 4px;
    list-style: none;
    border-radius: var(--radius);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--shadow);
  }
  .ac button {
    width: 100%;
    padding: 4px 8px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .ac li.sel button {
    background: var(--accent-soft);
  }
  .hint {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-bottom: 6px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--accent-soft);
    border: 1px solid var(--accent);
  }
  .hint-actions {
    display: flex;
    gap: 6px;
  }
  .editing-chip {
    margin: 0 0 4px 4px;
    font-size: 11.5px;
    color: var(--accent);
  }
</style>
