<!--
  Composer (GUI.md §3): ↩ sends, ⇧↩ newline. `/` opens command autocomplete; Tab completes
  nicks (and #channels after `#`); ↑ in an empty composer edits my last message; ↑/↓ walk
  input history otherwise. Pasting an invite link into a channel shows a join hint and is
  never sent by accident. Usage errors show inline under the composer.

  Files (SPEC §8.8): 📎 picks, pasting an image or dropping files (anywhere in the window,
  for the main composer) stages them as chips; ↩ uploads them in order, the typed text
  going with the first as its caption. The webview reads the bytes; no paths cross over.
-->
<script lang="ts">
  import { bufferKey, humanSize, MAX_FILE_SIZE, type BufferRef } from "../lib/api";
  import { submit } from "../lib/dispatch";
  import { pastedName } from "../lib/files";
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

  /** Files waiting for ↩ (picked, pasted, dropped). */
  let staged = $state<Array<{ key: number; file: File; name: string }>>([]);
  let stageSeq = 0;
  /** While uploading: "report.pdf (2 of 3)". */
  let uploading = $state<string | null>(null);
  let dragging = $state(false);
  let picker: HTMLInputElement | undefined = $state();
  const canAttach = $derived(buffer.kind === "channel" || buffer.kind === "query");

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
    if (r.pick) picker?.click();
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

  /** Stage files for sending; too-large ones are refused right here. */
  function stage(files: Iterable<File>) {
    if (!canAttach) {
      error = "files can be shared in channels and queries";
      return;
    }
    error = null;
    for (const f of files) {
      // A pasted screenshot arrives as "image.png": give it a findable name.
      const name = f.name && f.name !== "image.png" ? f.name : pastedName(f.type);
      if (f.size > MAX_FILE_SIZE) {
        error = `${name} is too large (${humanSize(f.size)}; the limit is ${humanSize(MAX_FILE_SIZE)})`;
        continue;
      }
      staged.push({ key: ++stageSeq, file: f, name });
    }
    queueMicrotask(() => ta?.focus());
  }

  async function sendFiles(caption: string) {
    busy = true;
    const total = staged.length;
    try {
      let i = 0;
      while (staged.length > 0) {
        const s = staged[0]!;
        i++;
        uploading = total > 1 ? `${s.name} (${i} of ${total})` : s.name;
        const bytes = new Uint8Array(await s.file.arrayBuffer());
        await app.backend.sendFile(buffer, s.name, bytes, i === 1 ? caption : "", threadRoot);
        staged.shift();
        if (i === 1) text = "";
      }
      reset();
    } catch (e) {
      error = `${staged[0]?.name ?? "file"} not sent: ${errText(e)}`;
    } finally {
      busy = false;
      uploading = null;
    }
  }

  async function send(force = false) {
    const input = text.trim();
    if (busy) return;
    if (staged.length > 0 && !editing) {
      error = null;
      await sendFiles(input);
      return;
    }
    if (!input) return;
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
    const files = [...(e.clipboardData?.files ?? [])];
    if (files.length > 0) {
      e.preventDefault();
      stage(files);
      return;
    }
    const t = e.clipboardData?.getData("text") ?? "";
    if (hasInviteLink(t) && buffer.kind !== "status") {
      linkHint = true;
    }
  }

  // Drag and drop (main composer): the whole window is the drop target. Tauri's own
  // file-drop handling is off (tauri.conf.json `dragDropEnabled`), so these are DOM events.
  const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes("Files");
  let dragDepth = 0;
  $effect(() => {
    if (!main) return;
    const enter = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      dragDepth++;
      dragging = true;
    };
    const over = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = canAttach ? "copy" : "none";
    };
    const leave = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      dragDepth = Math.max(0, dragDepth - 1);
      if (dragDepth === 0) dragging = false;
    };
    const drop = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      dragDepth = 0;
      dragging = false;
      if (!app.dialog) stage(e.dataTransfer?.files ?? []);
    };
    window.addEventListener("dragenter", enter);
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragenter", enter);
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  });
  // Staged files belong to the buffer they were added in (by key: the `buffer` object is
  // replaced on every update of the same buffer).
  const bufKey = $derived(bufferKey(buffer));
  let stagedFor = "";
  $effect(() => {
    if (bufKey !== stagedFor) {
      stagedFor = bufKey;
      staged = [];
    }
  });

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

  {#if staged.length > 0}
    <ul class="staged" aria-label="Files to send" data-testid="staged-files">
      {#each staged as s (s.key)}
        <li class="chip">
          <span class="fname" title={s.name}>📎 {s.name}</span>
          <span class="dim">{humanSize(s.file.size)}</span>
          <button
            class="x"
            aria-label={`Remove ${s.name}`}
            disabled={busy}
            onclick={() => (staged = staged.filter((x) => x.key !== s.key))}>✕</button
          >
        </li>
      {/each}
      <li class="dim hint-line">
        {#if uploading}Encrypting and uploading {uploading}…{:else}<kbd>↩</kbd> sends{text.trim() ? " with your text as the caption" : ""}{/if}
      </li>
    </ul>
  {/if}

  <input
    bind:this={picker}
    type="file"
    multiple
    hidden
    data-testid="file-input"
    onchange={(e) => {
      const el = e.currentTarget;
      stage(el.files ?? []);
      el.value = "";
    }}
  />

  <div class="box" class:err={!!error}>
    {#if nick && main}<span class="prompt mono" aria-hidden="true">[{nick}]</span>{/if}
    {#if canAttach}
      <button
        class="attach"
        title="Share a file (or drop one here, or paste an image)"
        aria-label="Attach a file"
        data-testid="attach"
        disabled={busy}
        onclick={() => picker?.click()}>📎</button
      >
    {/if}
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

{#if main && dragging}
  <div class="drop" data-testid="drop-overlay" aria-hidden="true">
    <div class="drop-box">
      {#if canAttach}
        Drop to share here
        <span class="dim">end-to-end encrypted · up to {humanSize(MAX_FILE_SIZE)}</span>
      {:else}
        Files can be shared in channels and queries
      {/if}
    </div>
  </div>
{/if}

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
  .attach {
    padding: 0 2px;
    border: 0;
    background: transparent;
    font-size: 14px;
    line-height: 20px;
    opacity: 0.7;
    cursor: pointer;
  }
  .attach:hover:not(:disabled) {
    opacity: 1;
  }
  .staged {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: 0 0 6px;
    padding: 0;
    list-style: none;
  }
  .staged .chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 320px;
    padding: 3px 4px 3px 9px;
    border-radius: 12px;
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    font-size: 12px;
  }
  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    unicode-bidi: isolate;
  }
  .dim {
    color: var(--fg-faint);
  }
  .x {
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    border-radius: 9px;
    background: transparent;
    color: var(--fg-dim);
    font-size: 10px;
  }
  .x:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .hint-line {
    font-size: 11.5px;
  }
  .drop {
    position: fixed;
    inset: 0;
    z-index: 90;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.35);
    pointer-events: none;
  }
  .drop-box {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 28px 40px;
    border: 2px dashed var(--accent);
    border-radius: var(--radius-lg);
    background: var(--bg-raised);
    font-size: 15px;
    font-weight: 600;
  }
  .drop-box .dim {
    font-size: 12px;
    font-weight: 400;
  }
</style>
