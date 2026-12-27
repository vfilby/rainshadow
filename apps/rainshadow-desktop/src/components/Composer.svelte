<!--
  Composer (REDESIGN §4; owner feedback 2026-12-10). A roomy rounded box with space around it
  that brightens on focus. No nick@network chip: who you are is in the sidebar's network band.
  Underneath, only what matters now (offline, transient hints); keys live in ⌘/. Above it,
  one slot: the command receipt while the input starts with `/`, else the audience line, which
  appears only when the people who can read the buffer changed since you last wrote there.

  Keys: ↩ sends, ⇧↩ newline. ↑/↓ walk input history (TUI semantics; edit your last message
  with ⌥↑ then `e`). ⌥↑/⌥↓ select a line in the list. Tab completes only when the caret follows
  a word (nicks, #channels) or a `/command` prefix; otherwise Tab moves focus (audit A2).
  The `/` autocomplete is an ARIA 1.2 combobox (audit A7); `:name` lists emoji in the same
  combobox (lib/emoji.ts) and a finished `:joy:` becomes 😂 as it's typed. While a line is selected, the
  composer shows the select-mode line (keys P3).

  Pasting an invite link into a channel shows a join hint and is never sent by accident.
  Files (SPEC §8.8): the clip picks, pasting an image or dropping files stages them as chips;
  ↩ uploads them in order, the typed text going with the first as its caption.
-->
<script lang="ts">
  import { bufferKey, humanSize, MAX_FILE_SIZE, shortId, type BufferRef } from "../lib/api";
  import { selectKeys } from "../lib/conversation";
  import { firstLink } from "../lib/markdown";
  import { submit } from "../lib/dispatch";
  import { pastedName } from "../lib/files";
  import { emojiQueryAt, searchEmoji, shortcodeAt, type EmojiHit } from "../lib/emoji";
  import { cleanLink, hasInviteLink, hhmm, isCreationLink, nickColorVar } from "../lib/format";
  import { errText } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import AudienceLine, { acknowledgeAudience } from "./AudienceLine.svelte";
  import CommandReceipt from "./CommandReceipt.svelte";
  import Icon from "./Icon.svelte";

  let {
    buffer,
    threadRoot = null,
    main = false,
    placeholder = "",
    hint = null,
  }: {
    buffer: BufferRef;
    threadRoot?: string | null;
    main?: boolean;
    placeholder?: string;
    /** What a send does here (thread: "replies stay here · #general sees the count"). */
    hint?: string | null;
  } = $props();

  const app = useApp();
  const uid = Math.random().toString(36).slice(2, 8);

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
  let acDismissed = $state(false);
  let tabState: { base: string; start: number; options: string[]; i: number } | null = null;

  const nick = $derived(buffer.kind === "status" ? null : app.myNick(buffer.network));
  const net = $derived(buffer.kind === "status" ? null : buffer.network);
  const offline = $derived(app.networkOffline(net));
  const where = $derived(app.view(bufferKey(buffer))?.dto.title ?? "");
  /** Bots at work here (SPEC §8.13): "orcabot is thinking…", in its thread if it said one. */
  const activity = $derived(app.activityFor(buffer, threadRoot));
  const density = $derived(app.densityOf(bufferKey(buffer)));
  const slash = $derived(text.startsWith("/") && !text.startsWith("//") && !editing);
  /** Select mode in this composer's buffer (main composer only). */
  const sel = $derived(main && app.selection && app.selection.key === bufferKey(buffer) ? app.selection.line : null);

  const ac = $derived.by(() => {
    const m = /^\/(\S*)$/.exec(text);
    if (!m || editing || acDismissed) return [];
    const q = m[1]!.toLowerCase();
    const hits = help.filter(([n]) => n.startsWith(q));
    // an exact, complete command name needs no list (the receipt takes over)
    if (hits.length === 1 && hits[0]![0] === q) return [];
    return hits.slice(0, 8);
  });
  const acOpen = $derived(ac.length > 0);
  const optId = (i: number) => `ac-${uid}-${i}`;

  // Emoji by name (lib/emoji.ts): `:ca` lists cat, cactus…; ↑↓ move, ⇥ or ↩ picks, Esc
  // dismisses that query. A finished `:joy:` becomes 😂 as it's typed.
  let emojiHits = $state<EmojiHit[]>([]);
  let emojiStart = 0;
  let emojiIndex = $state(0);
  /** Esc on the list: no suggestions for this `:word` while it's still being typed. */
  let emojiDismissed: { start: number; query: string } | null = null;
  const emojiOpen = $derived(emojiHits.length > 0);
  const emojiOptId = (i: number) => `emoji-${uid}-${i}`;

  /** Recompute the emoji suggestions for the text before the caret. */
  function updateEmoji() {
    const caret = ta?.selectionStart ?? text.length;
    const q = emojiQueryAt(text, caret);
    const d = emojiDismissed;
    const dismissed = !!q && !!d && q.start === d.start && q.query.startsWith(d.query);
    if (!dismissed) emojiDismissed = null;
    const hits = q && !dismissed ? searchEmoji(q.query, 8) : [];
    if (q && hits.length > 0) {
      if (q.start !== emojiStart || hits[0]!.name !== emojiHits[0]?.name) emojiIndex = 0;
      emojiStart = q.start;
    }
    emojiHits = hits;
  }

  function pickEmoji(i: number) {
    const hit = emojiHits[Math.min(i, emojiHits.length - 1)];
    const el = ta;
    if (!hit || !el) return;
    const caret = el.selectionStart ?? text.length;
    const insert = `${hit.emoji} `;
    text = text.slice(0, emojiStart) + insert + text.slice(caret);
    const pos = emojiStart + insert.length;
    emojiHits = [];
    queueMicrotask(() => {
      el.focus();
      el.setSelectionRange(pos, pos);
      autosize();
    });
  }

  /** `:name:` just closed before the caret → the emoji, caret after it. */
  function replaceShortcode() {
    const el = ta;
    if (!el) return;
    const caret = el.selectionStart ?? text.length;
    const sc = shortcodeAt(text, caret);
    if (!sc) return;
    text = text.slice(0, sc.start) + sc.emoji + text.slice(sc.end);
    const pos = sc.start + sc.emoji.length;
    queueMicrotask(() => el.setSelectionRange(pos, pos));
  }

  $effect(() => {
    void app.backend.commandHelp().then((h) => (help = h)).catch(() => {});
  });

  // Main composer: focus on buffer switch; consume composer requests. Never take focus from
  // an open dialog: buffer state refreshing behind the ⌘K palette (it loads members and the
  // directory) would otherwise move typing out of it.
  $effect(() => {
    if (!main) return;
    // the key, not the object: a buffer_updated replaces `buffer` and mustn't steal focus
    // from a selected line
    void bufKey;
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
    acDismissed = false;
    emojiHits = [];
    emojiDismissed = null;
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
    if (main) acknowledgeAudience(bufferKey(buffer));
    if (history[history.length - 1] !== input) history.push(input);
    if (history.length > 200) history.shift();
    reset();
  }

  /** Nick characters (IRC-ish): what counts as "the caret follows a word" for Tab. */
  const WORD = /[\p{L}\p{N}_\-[\]\\`^{}|~#]$/u;

  /** Complete the word before the caret. False when there's nothing to complete. */
  function completeTab(backward: boolean): boolean {
    const el = ta;
    if (!el) return false;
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
      if (options.length === 0) return false;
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
    return true;
  }

  function pickAc(i: number) {
    const pick = ac[Math.min(i, ac.length - 1)];
    if (pick) text = `/${pick[0]} `;
    acIndex = 0;
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== "Tab") tabState = null;
    // ⌥↑ / ⌥↓ select a line (keys P3), whatever the composer holds.
    if (main && e.altKey && !e.metaKey && !e.ctrlKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
      e.preventDefault();
      e.stopPropagation();
      app.requestSelect(e.key === "ArrowUp" ? -1 : 1);
      return;
    }
    // command autocomplete (combobox)
    if (acOpen) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        acIndex = (acIndex + (e.key === "ArrowDown" ? 1 : -1) + ac.length) % ac.length;
        return;
      }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey && !help.some(([n]) => `/${n}` === text))) {
        e.preventDefault();
        pickAc(acIndex);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        acDismissed = true;
        return;
      }
    }
    // emoji suggestions (the same combobox)
    if (emojiOpen && !e.isComposing) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        emojiIndex = (emojiIndex + (e.key === "ArrowDown" ? 1 : -1) + emojiHits.length) % emojiHits.length;
        return;
      }
      if ((e.key === "Tab" && !e.altKey && !e.metaKey && !e.ctrlKey) || (e.key === "Enter" && !e.shiftKey)) {
        e.preventDefault();
        pickEmoji(emojiIndex);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        emojiDismissed = emojiQueryAt(text, ta?.selectionStart ?? text.length);
        emojiHits = [];
        return;
      }
    }
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      void send();
      return;
    }
    if (e.key === "Tab" && !e.altKey && !e.metaKey && !e.ctrlKey) {
      // Tab completes only after a word or inside a /command; otherwise focus moves on (A2).
      const caret = ta?.selectionStart ?? text.length;
      const before = text.slice(0, caret);
      if (tabState || WORD.test(before)) {
        if (completeTab(e.shiftKey)) {
          e.preventDefault();
          return;
        }
        if (slash && !e.shiftKey && caret === text.length) {
          // no completion inside a command: ⇥ moves to the next argument
          e.preventDefault();
          text = `${text} `;
          return;
        }
      }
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
      if (slash) {
        e.preventDefault();
        e.stopPropagation();
        reset();
        return;
      }
      return;
    }
    // ↑/↓ walk input history (TUI semantics) from the first / last line.
    if (e.key === "ArrowUp" && !e.altKey && !e.metaKey && !editing) {
      const caretOnFirstLine = !text.slice(0, ta?.selectionStart ?? 0).includes("\n");
      if (caretOnFirstLine && history.length > 0) {
        e.preventDefault();
        if (histPos < 0) {
          stash = text;
          histPos = history.length;
        }
        histPos = Math.max(0, histPos - 1);
        text = history[histPos]!;
        queueMicrotask(autosize);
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
      queueMicrotask(autosize);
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

<div class="composer {density}" class:thread={!main} class:focusable={true}>
  <div class="wrap">
    {#if acOpen}
      <ul class="ac" role="listbox" id="ac-{uid}" aria-label="Commands" data-testid="command-ac">
        {#each ac as [name, usage], i (name)}
          <li role="option" id={optId(i)} aria-selected={i === acIndex} class:sel={i === acIndex}>
            <button
              tabindex="-1"
              onmousedown={(e) => {
                e.preventDefault();
                text = `/${name} `;
                ta?.focus();
              }}
            >
              <b class="mono">/{name}</b> <span class="dim">{usage.replace(/^\/\S+\s*/, "")}</span>
            </button>
          </li>
        {/each}
      </ul>
    {:else if emojiOpen}
      <ul class="ac emoji-ac" role="listbox" id="emoji-{uid}" aria-label="Emoji" data-testid="emoji-ac">
        {#each emojiHits as hit, i (hit.emoji)}
          <li role="option" id={emojiOptId(i)} aria-selected={i === emojiIndex} class:sel={i === emojiIndex}>
            <button
              tabindex="-1"
              onmousedown={(e) => {
                e.preventDefault();
                pickEmoji(i);
              }}
            >
              <span class="glyph" aria-hidden="true">{hit.emoji}</span> <span class="mono">:{hit.name}:</span>
            </button>
          </li>
        {/each}
        <li class="dim hint-line" aria-hidden="true"><kbd>↑↓</kbd> choose · <kbd>⇥</kbd> or <kbd>↩</kbd> insert · <kbd>esc</kbd> keep typing</li>
      </ul>
    {/if}

    {#if linkHint}
      <div class="hint-card" role="alert" data-testid="invite-hint">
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

    <!-- One slot above the input: the receipt for /commands, else the audience line. -->
    {#if slash && !acOpen && /^\/\S+/.test(text)}
      <CommandReceipt {text} {help} {where} />
    {:else if main && !editing}
      <AudienceLine {buffer} />
    {/if}

    {#if editing}
      <div class="editing-chip">
        editing your message · <kbd>↩</kbd> save · <kbd>esc</kbd> cancel · everyone who received the original still has it
      </div>
    {/if}

    {#if staged.length > 0}
      <ul class="staged" aria-label="Files to send" data-testid="staged-files">
        {#each staged as s (s.key)}
          <li class="chip">
            <span class="fname" title={s.name}><Icon name="clip" size={12} /> {s.name}</span>
            <span class="dim">{humanSize(s.file.size)}</span>
            <button
              class="x"
              aria-label={`Remove ${s.name}`}
              disabled={busy}
              onclick={() => (staged = staged.filter((x) => x.key !== s.key))}><Icon name="close" size={11} /></button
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

    <div class="box" class:err={!!error} class:selecting={!!sel}>
      <textarea
        bind:this={ta}
        bind:value={text}
        rows="1"
        {placeholder}
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={acOpen || emojiOpen}
        aria-controls={acOpen ? `ac-${uid}` : emojiOpen ? `emoji-${uid}` : undefined}
        aria-activedescendant={acOpen ? optId(Math.min(acIndex, ac.length - 1)) : emojiOpen ? emojiOptId(Math.min(emojiIndex, emojiHits.length - 1)) : undefined}
        aria-label={main ? `Message ${where}` : "Reply in thread"}
        aria-describedby={error ? `composer-error-${uid}` : `composer-hints-${uid}`}
        data-testid={main ? "composer" : "thread-composer"}
        spellcheck="true"
        {onkeydown}
        {onpaste}
        oninput={(e) => {
          autosize();
          if (!hasInviteLink(text)) linkHint = false;
          acIndex = 0;
          acDismissed = false;
          if (e instanceof InputEvent && e.data === ":") replaceShortcode();
          updateEmoji();
        }}
        onclick={updateEmoji}
        onkeyup={(e) => {
          if (e.key.startsWith("Arrow") || e.key === "Home" || e.key === "End") updateEmoji();
        }}
      ></textarea>
      {#if canAttach}
        <button
          class="attach"
          title="Share a file (or drop one here, or paste an image)"
          aria-label="Attach a file"
          data-testid="attach"
          disabled={busy}
          onclick={() => picker?.click()}><Icon name="clip" size={15} /></button
        >
      {/if}
      {#if sel}
        <div class="mode" data-testid="select-mode" aria-hidden="true">
          <span class="badge-select">select</span>
          <b style:color={nickColorVar(sel.nick)}>{sel.nick}</b>
          <span class="mono t">{hhmm(sel.ts_ms)}</span>
          {#if sel.id}<span class="mono id">{shortId(sel.id)}</span>{/if}
          {#each selectKeys({ mine: sel.mine, id: sel.id, file: sel.file, link: !!firstLink(sel.text) }) as k (k.key)}
            <span class="key" class:off={!k.on}><kbd>{k.key}</kbd> {k.word}</span>
          {/each}
          <span class="key right"><kbd>↑↓</kbd> move</span>
          <span class="key"><kbd>esc</kbd> type</span>
        </div>
      {/if}
    </div>
    {#if error}
      <div class="error-text err-line" id="composer-error-{uid}" role="alert" data-testid="composer-error">{error}</div>
    {/if}
    <!-- Only what's worth saying right now: offline, or a transient hint. Keys live in ⌘/. -->
    <div class="hints" id="composer-hints-{uid}" data-testid="composer-hints">
      {#if activity.length}
        <span class="activity" aria-live="polite" data-testid="bot-activity">{activity.join(" · ")}</span>
      {/if}
      {#if offline && main}
        <span class="offline"><Icon name="rain" size={12} /> offline · sends when the server is back</span>
      {:else if hint}
        <span>{hint}</span>
      {/if}
    </div>
  </div>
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
    padding: 10px 28px 20px;
    background: var(--bg-chat);
    font-size: 13px;
  }
  /* Letter: the composer sits under the reading column, at the left like it */
  .composer.letter:not(.thread) .wrap {
    font-size: 14.5px;
    max-width: calc(66ch + 64px + 32px);
    margin: 0;
    padding: 0 8px 0 52px;
  }
  .composer.letter:not(.thread) .wrap > * {
    font-size: 13px;
  }
  .composer.thread {
    padding: 10px 20px 18px;
  }
  .wrap {
    position: relative;
  }
  /* A box with room to breathe; focus brightens its edge (and stays visible). */
  .box {
    position: relative;
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 11px 10px 11px 14px;
    border: 1px solid var(--border-input, var(--border-strong));
    border-radius: var(--radius-lg, 11px);
    background: var(--bg-raised);
    box-shadow: var(--elev-1, none);
    transition:
      border-color var(--dur-quick, 110ms) var(--ease-settle, ease),
      box-shadow var(--dur-quick, 110ms) var(--ease-settle, ease);
  }
  .box:focus-within {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 22%, transparent);
  }
  .box.err {
    border-color: var(--danger);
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
    font-size: 14px;
    line-height: 20px;
  }
  textarea:focus-visible {
    box-shadow: none;
    outline: none;
  }
  .attach {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    margin-top: -2px;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    color: var(--fg-muted);
    cursor: pointer;
  }
  .attach:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .hints {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 0 4px;
    font-size: 11.5px;
    color: var(--fg-muted);
  }
  .hints:not(:empty) {
    margin-top: 6px;
  }
  .hints kbd {
    font-size: 10.5px;
  }
  .activity {
    font-style: italic;
    opacity: 0.85;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .offline {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--rain);
  }
  .err-line {
    margin: 0 2px 4px;
    font-size: 12px;
  }
  .ac {
    position: absolute;
    left: 0;
    right: 0;
    bottom: calc(100% - 28px);
    z-index: 10;
    margin: 0;
    padding: 4px;
    list-style: none;
    border-radius: var(--radius-lg, 11px);
    border: 1px solid var(--border-strong);
    background: var(--bg-raised);
    box-shadow: var(--elev-2, var(--shadow));
  }
  .ac button {
    width: 100%;
    min-height: 26px;
    padding: 3px 8px;
    border: 0;
    border-radius: var(--radius-sm, 5px);
    background: transparent;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-size: 12.5px;
  }
  .ac li.sel button {
    background: var(--accent-soft);
  }
  /* by the text, not across the whole box */
  .emoji-ac {
    right: auto;
    min-width: 260px;
    max-width: 100%;
  }
  .emoji-ac .glyph {
    display: inline-block;
    width: 1.6em;
    font-size: 15px;
    text-align: center;
  }
  .emoji-ac .hint-line {
    padding: 4px 8px 2px;
    font-size: 11px;
  }
  .hint-card {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-bottom: 8px;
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
    margin: 0 0 6px 2px;
    font-size: 11.5px;
    color: var(--accent);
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
    display: inline-flex;
    align-items: center;
    gap: 4px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    unicode-bidi: isolate;
  }
  .dim {
    color: var(--fg-muted);
  }
  .x {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 12px;
    background: transparent;
    color: var(--fg-dim);
  }
  .x:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--fg);
  }
  .hint-line {
    font-size: 11.5px;
  }
  /* select mode (keys P3): the mode line covers the input while a line is selected */
  .mode {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    display: flex;
    align-items: center;
    flex-wrap: nowrap;
    overflow: hidden;
    white-space: nowrap;
    gap: 8px;
    padding: 0 12px;
    background: var(--bg-raised);
    font-size: 12px;
    color: var(--fg-dim);
  }
  .box.selecting {
    border-color: var(--accent);
  }
  .badge-select {
    padding: 1px 6px;
    border-radius: var(--radius-xs, 3px);
    background: var(--accent);
    color: var(--accent-fg);
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.06em;
  }
  .mode .t,
  .mode .id {
    color: var(--fg-muted);
    font-size: 11px;
  }
  .key.off {
    opacity: 0.45;
  }
  .key.right {
    margin-left: auto;
  }
  .drop {
    position: fixed;
    inset: 0;
    z-index: 90;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--scrim, rgba(0, 0, 0, 0.35));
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
