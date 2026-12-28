<!--
  Message pane (REDESIGN §3). Rows come from lib/conversation.ts `buildRows`: day headings,
  the unread line ("3 new since you stepped away at 18:20", calm P3), runs in Letter,
  weather lines (adjacent notices folded, calm P5), seams for membership changes in channels
  (trust P2), and the start-of-history ridge. Scroll anchoring: stick to the bottom; keep the
  position when older history is prepended; open at the unread line.

  Keyboard (keys P3, audit A4): the list is one tab stop with a roving tabindex over lines.
  ⌥↑ (from anywhere, via `app.selectRequest`) selects the newest line; ↑↓ move; r reply in
  thread, t open thread, + react, e edit (own), y copy id, u mark unread, i why (own);
  Esc goes back to the composer. The composer shows the mode line from `app.selection`.
-->
<script lang="ts">
  import { here, keys } from "../lib/platform";
  import { tick, untrack } from "svelte";
  import { bufferKey, copyText } from "../lib/api";
  import {
    buildRows,
    seamText,
    selectAction,
    threadHint,
    unreadLabel,
    weatherSentence,
    type LineCommand,
    type Row,
  } from "../lib/conversation";
  import { dayLabel, hhmm, lineTime, timeColumn } from "../lib/format";
  import { firstLink, mdPlain } from "../lib/markdown";
  import { threadRoot, type BufView, type UiLine } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import {
    applySettings,
    clampNickWidth,
    NICK_WIDTH_DEFAULT,
    NICK_WIDTH_MAX,
    NICK_WIDTH_MIN,
    nickWidthAfterDrag,
  } from "../lib/state/settings";
  import ridge from "../assets/mark-ridge.svg?raw";
  import MessageLine from "./MessageLine.svelte";
  import Mountains from "./Mountains.svelte";

  let { view }: { view: BufView } = $props();

  const app = useApp();
  // Anchor on the view, not its buffer id: a view keeps its scroll position whatever
  // buffer_renamed does to it.
  const key = $derived(view);
  const bkey = $derived(bufferKey(view.dto.id));
  const byId = $derived(new Map(view.lines.filter((l) => l.id).map((l) => [l.id!, l])));
  /** Panel mode (default): replies live in the thread panel, not the channel. */
  const lines = $derived(app.settings.threads_inline ? view.lines : view.lines.filter((l) => !l.reply_to));
  const density = $derived(app.densityOf(bkey));
  /** Log: a wider time column once lines from before today (stamped with their date) are loaded. */
  const tsCol = $derived(density === "log" ? (timeColumn(lines.map((l) => lineTime(l.ts_ms))) ?? undefined) : undefined);
  const kind = $derived(view.dto.id.kind);
  const myNick = $derived(kind === "status" ? null : app.myNick(view.dto.id.kind === "status" ? null : view.dto.id.network));
  const netName = $derived(view.dto.id.kind === "status" ? "" : (app.net(view.dto.id.network)?.name ?? ""));
  const rows: Row<UiLine>[] = $derived(
    buildRows(lines, { density, dividerKey: view.dividerKey, channel: kind === "channel", myNick }),
  );

  /** The previous mark_read time (C14), as it was when this buffer opened. */
  const since = untrack(() => {
    const r = view.dto.read;
    if (!r) return null;
    // opening marks read: if that already happened, the time before it is the one we want
    const t = r.at_ms > Date.now() - 3000 ? r.prev_at_ms : r.at_ms;
    return t > 0 ? t : null;
  });
  $effect(() => {
    void app.loadThreads(view.dto.id);
  });
  const unreadCount = $derived.by(() => {
    const i = view.dividerKey ? lines.findIndex((l) => l._k === view.dividerKey) : -1;
    if (i < 0) return 0;
    return lines.slice(i).filter((l) => !l.mine && l.kind !== "notice" && !l.local).length;
  });
  /** Lines at and after the unread line (they get the wash). */
  const fresh = $derived.by(() => {
    const i = view.dividerKey ? lines.findIndex((l) => l._k === view.dividerKey) : -1;
    return new Set(i < 0 ? [] : lines.slice(i).map((l) => l._k));
  });
  const unreadAfter = (l: UiLine) => fresh.has(l._k);
  /** The faint wash under the unread line fades a few seconds after the buffer is read. */
  let washed = $state(true);
  /** The root of a line's thread, from the loaded lines (as threadRoot, without its map). */
  function rootOf(l: UiLine & { id: string }): string {
    let cur = l.id;
    for (let p: string | null | undefined = l.reply_to, i = 0; p && i < 64; p = byId.get(p)?.reply_to, i++) cur = p;
    return cur;
  }
  /** Bots at work (SPEC §8.13): under the newest shown message of their thread, else at the bottom. */
  const shown = $derived(
    rows.flatMap((r) => (r.type === "line" && r.line.id ? [{ id: r.line.id, root: rootOf(r.line as UiLine & { id: string }) }] : [])),
  );
  const activity = $derived(app.activityIn(view.dto.id, shown));
  /** An activity row coming or going at the bottom keeps a reader there at the bottom. */
  const activitySig = $derived([...activity.inline].join("\n") + "\n" + activity.bottom.map((b) => b.text).join("\n"));

  $effect(() => {
    if (!view.dividerKey || !app.windowFocused) return;
    const t = setTimeout(() => (washed = false), 4000);
    return () => clearTimeout(t);
  });

  /** Thread hints per root (panel mode): who replied, when last, from loaded lines. */
  const threads = $derived.by(() => {
    const out = new Map<string, { nicks: string[]; last: number }>();
    for (const l of view.lines) {
      if (!l.reply_to) continue;
      const r = threadRoot(view.lines, l.reply_to);
      const t = out.get(r) ?? { nicks: [], last: 0 };
      if (!t.nicks.includes(l.nick)) t.nicks.push(l.nick);
      t.last = Math.max(t.last, l.ts_ms);
      out.set(r, t);
    }
    return out;
  });
  function hintFor(l: UiLine) {
    if (!l.id || l.reply_count <= 0 || app.settings.threads_inline) return null;
    // the core's summary (C15) when it has one, else what the loaded lines say
    const s = app.threadOf(view.dto.id, l.id);
    const t = threads.get(l.id);
    const full = threadHint({
      count: s?.replies || l.reply_count,
      nicks: s?.repliers ?? t?.nicks ?? [],
      lastMs: s?.last_reply_ms || t?.last || null,
      following: s?.following ?? false,
    });
    const [count, ...rest] = full.split(" · ");
    const n = s?.new_replies ?? 0;
    const fresh = n > 0 ? `${n} new` : app.threadNew.has(l.id) ? "new" : null;
    return { count: count!, rest: rest.join(" · "), fresh };
  }

  let scroller: HTMLDivElement | undefined = $state();
  let atBottom = true;
  let lastKey: BufView | null = null;
  let lastCount = 0;
  let lastFirst: string | undefined;
  let loadingOlder = false;
  /** Screen-reader announcement: only new incoming lines, never history pages. */
  let announce = $state("");
  /** Expanded weather lines (by row key). */
  let open = $state(new Set<string>());

  function onscroll() {
    const el = scroller;
    if (!el || lastKey !== key) return; // not anchored yet: ignore layout-driven scrolls
    atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    if (el.scrollTop < 80 && view.hasOlder && !view.loading && !loadingOlder) void older();
  }

  /** Only the reader's own scrolling (wheel, touch, scrollbar, scroll keys) ends a "Mark
   *  unread" hold; following new lines to the bottom doesn't. */
  const SCROLL_KEYS = new Set(["PageUp", "PageDown", "Home", "End", " ", "ArrowUp", "ArrowDown"]);
  function userScroll(e: Event) {
    if (e.type === "pointerdown" && e.target !== scroller) return; // the scrollbar, not a line
    if (e.type === "keydown" && (e.target !== scroller || !SCROLL_KEYS.has((e as KeyboardEvent).key))) return;
    if (app.readHold === bkey) app.releaseRead();
  }

  async function older() {
    const el = scroller;
    if (!el) return;
    loadingOlder = true;
    const prevH = el.scrollHeight;
    const prevTop = el.scrollTop;
    await app.loadOlder(view);
    await tick();
    el.scrollTop = el.scrollHeight - prevH + prevTop;
    loadingOlder = false;
  }

  // Scroll anchoring: new buffer → unread line or bottom; new lines at the end → follow if at bottom.
  $effect(() => {
    const count = lines.length;
    const first = lines[0]?._k;
    const k = key;
    const loaded = view.loaded;
    void tick().then(() => {
      const el = scroller;
      if (!el || !loaded) return;
      if (k !== lastKey) {
        lastKey = k;
        atBottom = true;
        const div = view.dividerKey ? el.querySelector<HTMLElement>(".unread-line") : null;
        if (div) div.scrollIntoView({ block: "center" });
        else el.scrollTop = el.scrollHeight;
      } else if (count > lastCount && first === lastFirst) {
        if (atBottom) el.scrollTop = el.scrollHeight;
        const last = lines[count - 1];
        if (last && !last.mine && !last.local) {
          announce = last.kind === "notice" ? last.text : `${last.nick}: ${mdPlain(last.text)}`;
        }
      }
      lastCount = count;
      lastFirst = first;
    });
  });

  $effect(() => {
    void activitySig;
    void tick().then(() => {
      if (scroller && lastKey === key && atBottom) scroller.scrollTop = scroller.scrollHeight;
    });
  });

  function jump(id: string) {
    const el = scroller?.querySelector<HTMLElement>(`#msg-${CSS.escape(id)}`);
    if (!el) {
      app.toast("that message is further back; load older history to see it");
      return;
    }
    el.scrollIntoView({ block: "center", behavior: "smooth" });
    el.classList.add("flash");
    setTimeout(() => el.classList.remove("flash"), 1400);
  }

  /** A reply right after its parent, or after another reply to the same parent, doesn't
   *  repeat the quote: a small ↳ marks it instead. */
  function quoteCollapsed(l: UiLine, prev: UiLine | undefined): boolean {
    if (!l.reply_to || !prev) return false;
    return prev.id === l.reply_to || prev.reply_to === l.reply_to;
  }
  const prevOf = $derived(new Map(lines.map((l, i) => [l._k, lines[i - 1]])));

  // ----- select mode (roving tabindex) -----

  /** Selectable lines in order: speech and Log notices (not seams or folded weather). */
  const selectable = $derived(rows.filter((r): r is Extract<Row<UiLine>, { type: "line" }> => r.type === "line").map((r) => r.line));
  const selKey = $derived(app.selection && app.selection.key === bkey ? app.selection.line._k : null);
  /** The one tab stop: the selected line, else the newest. */
  const stopKey = $derived(selKey ?? selectable[selectable.length - 1]?._k ?? null);
  let cmd = $state<{ k: string; c: LineCommand } | null>(null);
  let cmdN = 0;

  function focusLine(k: string) {
    const el = scroller?.querySelector<HTMLElement>(`[data-k="${CSS.escape(k)}"] > [data-testid="line"]`);
    el?.focus({ preventScroll: true });
    el?.scrollIntoView({ block: "nearest" });
  }

  function select(l: UiLine | undefined) {
    if (!l) return;
    app.selection = { key: bkey, line: l };
    void tick().then(() => focusLine(l._k));
  }

  function exitSelect() {
    app.selection = null;
    app.requestComposer({});
  }

  let lastReq = untrack(() => app.selectRequest?.n ?? 0);
  $effect(() => {
    const r = app.selectRequest;
    if (!r || r.n === lastReq) return;
    lastReq = r.n;
    untrack(() => {
      if (app.dialog) return;
      const i = selKey ? selectable.findIndex((l) => l._k === selKey) : -1;
      if (i < 0) select(selectable[selectable.length - 1]);
      else select(selectable[Math.max(0, Math.min(selectable.length - 1, i + r.dir))]);
    });
  });

  // `/why <msgid>`: open that line's path popover; a line that isn't on screen prints instead.
  let lastPath = untrack(() => app.pathRequest?.n ?? 0);
  $effect(() => {
    const r = app.pathRequest;
    if (!r || r.n === lastPath || r.key !== bkey) return;
    lastPath = r.n;
    untrack(() => {
      const l = selectable.find((x) => x.id === r.id);
      if (l) {
        select(l);
        cmd = { k: l._k, c: { action: "why", n: ++cmdN } };
        return;
      }
      void app.backend.messagePath(view.dto.id, r.id).then(
        (p) => {
          const at = (ms: number) => new Date(ms).toLocaleTimeString();
          app.info(`why ${r.id.slice(0, 6)}: written ${at(p.written_ms)}${p.sent_ms ? `, sealed and sent to ${p.server_url.replace(/^\w+:\/\//, "")} at ${at(p.sent_ms)}` : ` (${p.state})`}`);
          app.info(`  held until ${new Date(p.held_until_ms).toLocaleString()}; read? rainshadow can't know. The server is never told who fetched it.`);
        },
        (e) => app.toast(String((e as { message?: string }).message ?? e)),
      );
    });
  });

  function onkeydown(e: KeyboardEvent) {
    const t = e.target as HTMLElement;
    if (t.dataset.testid !== "line") return; // keys inside a line's controls are theirs
    const k = t.parentElement?.dataset.k;
    const l = selectable.find((x) => x._k === k);
    if (!l) return;
    const link = l.file ? null : firstLink(l.text);
    const a = selectAction(e, { mine: l.mine, id: l.id, hasThread: l.reply_count > 0, hasFile: !!l.file, hasLink: !!link });
    if (!a) return;
    e.preventDefault();
    e.stopPropagation();
    const i = selectable.indexOf(l);
    const send = (action: LineCommand["action"]) => (cmd = { k: l._k, c: { action, n: ++cmdN } });
    switch (a) {
      case "up":
        return select(selectable[Math.max(0, i - 1)]);
      case "down":
        if (i >= selectable.length - 1) return exitSelect();
        return select(selectable[i + 1]);
      case "first":
        return select(selectable[0]);
      case "last":
        return select(selectable[selectable.length - 1]);
      case "exit":
        return exitSelect();
      case "reply":
      case "thread":
        return openThread(l, a === "reply" ? "reply" : "key");
      case "save":
        if (l.id) void app.saveFile(view.dto.id, l.id).catch(() => {}); // toasted
        return;
      case "open":
        if (link) void app.openLink(link);
        else if (l.id) void app.openFile(view.dto.id, l.id).catch(() => {});
        return;
      case "copy":
        if (l.id) void copyText(app.backend, l.id).then((ok) => ok && app.toast(`copied message id ${l.id!.slice(0, 6)}`));
        return;
      case "react":
      case "edit":
      case "why":
      case "unread":
        return send(a);
    }
  }

  /** Open a line's thread (its root's, for a reply). `reply`: the thread composer takes focus;
   *  `key` (t): the selected line keeps it; `mouse`: focus goes where the click put it. */
  function openThread(l: UiLine, how: "reply" | "mouse" | "key") {
    if (!l.id) return;
    const root = l.reply_to ? threadRoot(view.lines, l.reply_to) : l.id;
    void app.openThread(view.dto.id, root);
    if (how === "key") void tick().then(() => focusLine(l._k));
    else app.selection = null;
  }

  function onfocusin(e: FocusEvent) {
    const t = e.target as HTMLElement;
    if (t.dataset.testid !== "line") return;
    const l = selectable.find((x) => x._k === t.parentElement?.dataset.k);
    if (l && selKey !== l._k) app.selection = { key: bkey, line: l };
  }
  function onfocusout(e: FocusEvent) {
    const to = e.relatedTarget as Node | null;
    if (to && scroller?.contains(to)) return;
    if (app.selection?.key === bkey) app.selection = null;
  }

  /** Nothing said yet (notices and seams don't count): the empty state teaches (identity P8). */
  const quiet = $derived(
    kind === "network" ? lines.length === 0 : kind !== "status" && !lines.some((l) => l.kind !== "notice" || l.local),
  );

  const kindWord = $derived(
    kind === "channel" ? (view.dto.closed ? "secret channel" : view.dto.invite_only ? "invite-only channel" : "open channel") : "",
  );

  // ----- nick column grip (Log layout) -----
  // A thin handle over the gap between the nick column and the text. Dragging it sets
  // `--nick-col` live, in whole characters; letting go saves `nick_width`. Double-click
  // goes back to the default; ← → Home End work from the keyboard (a window splitter).
  let grip = $state<HTMLElement | null>(null);
  let chProbe = $state<HTMLElement | null>(null);
  /** The width while dragging (the saved setting otherwise). */
  let gripLive = $state<number | null>(null);
  let drag: { x: number; start: number; chPx: number } | null = null;
  const nickWidth = $derived(gripLive ?? app.settings.nick_width);

  function setNickWidth(n: number, save: boolean) {
    const w = clampNickWidth(n);
    gripLive = save ? null : w;
    if (save) {
      if (w !== app.settings.nick_width) void app.updateSettings({ nick_width: w });
      else applySettings(app.settings); // undo a live preview that landed where it started
    } else document.documentElement.style.setProperty("--nick-col", `${w}ch`);
  }
  function gripDown(e: PointerEvent) {
    if (e.button !== 0 || !grip) return;
    e.preventDefault();
    // 1ch of the pane's font, measured rather than assumed (the font and size are settings)
    const chPx = chProbe?.getBoundingClientRect().width ?? 0;
    drag = { x: e.clientX, start: app.settings.nick_width, chPx };
    grip.setPointerCapture(e.pointerId);
    document.body.style.cursor = "col-resize";
  }
  function gripMove(e: PointerEvent) {
    if (!drag) return;
    setNickWidth(nickWidthAfterDrag(drag.start, e.clientX - drag.x, drag.chPx), false);
  }
  function gripUp(e: PointerEvent) {
    if (!drag) return;
    const w = nickWidthAfterDrag(drag.start, e.clientX - drag.x, drag.chPx);
    drag = null;
    document.body.style.cursor = "";
    setNickWidth(w, true);
  }
  function gripKey(e: KeyboardEvent) {
    const cur = app.settings.nick_width;
    const next =
      e.key === "ArrowLeft" ? cur - 1
      : e.key === "ArrowRight" ? cur + 1
      : e.key === "Home" ? NICK_WIDTH_MIN
      : e.key === "End" ? NICK_WIDTH_MAX
      : null;
    if (next === null) return;
    e.preventDefault();
    setNickWidth(next, true);
  }
</script>

<div class="sr-only" aria-live="polite" aria-atomic="true" data-testid="announce">{announce}</div>
<div class="pane-wrap" style:--ts-col={tsCol}>
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="pane scroll {density}"
  bind:this={scroller}
  {onscroll}
  onwheel={userScroll}
  ontouchmove={userScroll}
  onpointerdown={userScroll}
  onkeydowncapture={userScroll}
  {onkeydown}
  {onfocusin}
  {onfocusout}
  data-testid="messages"
  data-density={density}
  role="region"
  aria-label="Messages in {view.dto.title}"
>
  {#if view.banner}
    <div class="banner" role="alert">
      <span>
        {view.banner}
        {#if view.bannerDetail}
          <details class="banner-detail"><summary>Details</summary><code>{view.bannerDetail}</code></details>
        {/if}
      </span>
      <button class="icon-btn" aria-label="Dismiss" onclick={() => { view.banner = null; view.bannerDetail = null; }}>✕</button>
    </div>
  {/if}

  <div class="col">
    {#if view.dto.id.kind === "status"}
      <div class="status-hero">
        <Mountains size={112} />
        <h2>r a i n s h a d o w</h2>
        <p>Gather where the storm doesn't reach. Private communication sheltered from the clouds.</p>
        <p class="dim">Global notices and errors land here. <kbd>{keys("⌘K")}</kbd> jumps anywhere, <kbd>/help</kbd> lists commands.</p>
      </div>
    {/if}

    {#if view.hasOlder}
      <div class="older">
        <button class="btn ghost" onclick={older} disabled={view.loading} data-testid="load-older">
          {view.loading ? "loading…" : "Load older messages"}
        </button>
      </div>
    {:else if view.loaded && kind !== "status" && lines.length > 0}
      <div class="start" data-testid="start-of-history">
        <span class="ridge" aria-hidden="true">{@html ridge}</span>
        <p>
          <span class="quiet">The beginning of {kind === "query" ? `your messages with ${view.dto.title}` : view.dto.title}</span>
          {#if kindWord}<span class="meta"> · {kindWord} on {netName}</span>{:else if kind === "query"}<span class="meta"> · on {netName}</span>{/if}
        </p>
      </div>
    {/if}

    {#if !view.loaded}
      <div class="empty dim" aria-busy="true">loading…</div>
    {/if}

    {#each rows as row (row.key)}
      {#if row.type === "day"}
        <div class="day" role="separator" aria-label={dayLabel(row.ts)}><span>{dayLabel(row.ts)}</span></div>
      {:else if row.type === "unread"}
        <div class="unread-line" role="separator" data-testid="new-divider">
          <span>{unreadLabel(unreadCount, since)}</span>
        </div>
      {:else if row.type === "weather"}
        {@const many = row.lines.length > 1}
        {@const last = row.lines[row.lines.length - 1]!}
        <div class="weather" data-testid="weather">
          {#if many}
            <button class="weather-btn" aria-expanded={open.has(row.key)} onclick={() => {
              const n = new Set(open);
              if (n.has(row.key)) n.delete(row.key); else n.add(row.key);
              open = n;
            }}>
              <span class="w-dot" aria-hidden="true"></span>
              <span class="w-text">{weatherSentence(row.lines)}</span>
              <time class="mono">{lineTime(last.ts_ms)}</time>
            </button>
          {:else}
            <span class="w-dot" aria-hidden="true"></span>
            <span class="w-text">{weatherSentence(row.lines)}</span>
            <time class="mono">{lineTime(last.ts_ms)}</time>
          {/if}
          {#if many && open.has(row.key)}
            <ul class="w-list" data-testid="weather-expanded">
              {#each row.lines as w (w._k)}
                <li><time class="mono">{lineTime(w.ts_ms)}</time> {w.text}</li>
              {/each}
            </ul>
          {/if}
        </div>
      {:else if row.type === "seam"}
        {@const t = seamText(row.seam, view.dto.title)}
        {#if row.seam.action === "created" || row.seam.action === "you_joined" || row.seam.action === "from_device"}
          <div class="origin" data-testid="seam" data-action={row.seam.action}>
            <p><b>{t.head}</b> {t.after}</p>
            {#if row.seam.action === "created" && view.dto.closed}
              <p class="dim">
                It's a secret channel: the rest of {netName} can't see its name, topic or who is in it. The tag
                <code>~{view.dto.title.split("~")[1] ?? ""}</code> comes from the channel itself and is the same on every member's screen.
              </p>
            {/if}
          </div>
        {:else}
          <div class="seam" class:out={row.seam.action === "left" || row.seam.action === "removed" || row.seam.action === "removing"} class:settling={row.seam.action === "removing"} data-testid="seam" data-action={row.seam.action}>
            <time class="mono" title={new Date(row.line.ts_ms).toLocaleString()}>{hhmm(row.line.ts_ms)}</time>
            <div>
              <p class="s-head"><span class="mark mono">{t.mark}</span> {t.head}</p>
              <p class="s-after">{t.after}</p>
            </div>
          </div>
        {/if}
      {:else}
        {@const l = row.line}
        {@const prev = prevOf.get(l._k)}
        <div class="row" class:wash={washed && view.dividerKey !== null && unreadAfter(l)} data-k={l._k}>
          <MessageLine
            line={l}
            buffer={view.dto.id}
            parent={l.reply_to ? byId.get(l.reply_to) : undefined}
            quote={!quoteCollapsed(l, prev)}
            {density}
            head={row.head}
            selected={selKey === l._k}
            tabindex={stopKey === l._k ? 0 : -1}
            hint={hintFor(l)}
            activity={l.id ? (activity.inline.get(l.id) ?? null) : null}
            command={cmd?.k === l._k ? cmd.c : null}
            onjump={jump}
            onopenthread={openThread}
          />
        </div>
      {/if}
    {/each}
    {#if view.loaded && quiet}
      <div class="empty" data-testid="empty-state">
        <span class="ridge big" aria-hidden="true">{@html ridge}</span>
        {#if kind === "channel"}
          <h2>Quiet up here.</h2>
          <p>
            Nothing has been said in {view.dto.title} yet. Whatever you write is sealed for its members on {here()},
            before it leaves for the server.
          </p>
          <p class="hint">Invite someone with <code>/invite nick</code>, or set a topic with <code>/topic</code>.</p>
        {:else if kind === "query"}
          <h2>Just the two of you.</h2>
          <p>Only {view.dto.title} and you can read what's written here. The server sees sealed blobs, not names.</p>
        {:else}
          <h2>Network notices.</h2>
          <p>Joins, nick changes and ops for {view.dto.title} appear here. Channels live in the sidebar.</p>
        {/if}
      </div>
    {/if}
    {#each activity.bottom as a (a.thread ?? "")}
      <div class="activity-row" aria-live="polite" data-testid="activity-bottom">
        {#if a.thread}
          {@const root = a.thread}
          <button class="activity-link" title="Open the thread" onclick={() => void app.openThread(view.dto.id, root)}>{a.text}</button>
        {:else}
          <span>{a.text}</span>
        {/if}
      </div>
    {/each}
    <div class="tail"></div>
  </div>
</div>
{#if density === "log"}
  <!-- A window splitter: role=separator with a value is interactive by the ARIA pattern. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    class="nick-grip"
    class:dragging={gripLive !== null}
    role="separator"
    aria-orientation="vertical"
    aria-label="Nick column width"
    aria-valuenow={nickWidth}
    aria-valuemin={NICK_WIDTH_MIN}
    aria-valuemax={NICK_WIDTH_MAX}
    aria-valuetext="{nickWidth} characters"
    title="Drag to resize the nick column"
    tabindex="0"
    data-testid="nick-grip"
    bind:this={grip}
    onpointerdown={gripDown}
    onpointermove={gripMove}
    onpointerup={gripUp}
    onpointercancel={gripUp}
    ondblclick={() => setNickWidth(NICK_WIDTH_DEFAULT, true)}
    onkeydown={gripKey}
  >
    <span class="ch-probe" aria-hidden="true" bind:this={chProbe}></span>
  </div>
{/if}
</div>

<style>
  .pane-wrap {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
  }
  /* The grip sits on the 10px gap between the nick column and the text: the Log line's
     16px padding, its time column (--ts-col, 3.4em unless older lines carry a date), the 10px gap, and the nick column (plus 1.6em for the avatar), in the pane's
     own font and size so `ch` and `em` resolve as they do in MessageLine's grid. */
  .nick-grip {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 12px;
    font-size: var(--msg-size, 13px);
    left: calc(16px + var(--ts-col, 3.4em) + 10px + var(--nick-col, 10ch) + 1.6em - 1px);
    cursor: col-resize;
    touch-action: none;
    z-index: 1;
    border-radius: 0;
    outline: none;
  }
  .nick-grip::after {
    content: "";
    position: absolute;
    top: 8px;
    bottom: 10px;
    left: 4px;
    width: 2px;
    border-radius: 1px;
    background: var(--accent);
    opacity: 0;
    transition: opacity var(--dur-quick, 110ms) var(--ease-settle, ease);
  }
  .nick-grip:hover::after,
  .nick-grip:focus-visible::after {
    opacity: 0.35;
  }
  .nick-grip.dragging::after {
    opacity: 0.7;
  }
  .ch-probe {
    position: absolute;
    visibility: hidden;
    width: 1ch;
    height: 1px;
  }

  .pane {
    flex: 1;
    min-height: 0;
    padding: 8px 0 10px;
    background: var(--bg-chat);
    /* calm P1: a 64px time gutter and a 66ch measure. The column sits at the left of the
       pane (owner feedback 2026-12-14: centring it left a wide empty band on a big window);
       the space a wide window has left over is on the right. */
    --gutter: 64px;
    /* Settings → Message size (--msg-size, Log's size); Letter reads 1.5px larger (P1's 14.5 at
       the default 13). */
    --read-size: calc(var(--msg-size, 13px) + 1.5px);
  }
  .col {
    position: relative;
  }
  .letter .col {
    font-size: var(--read-size);
    --measure: 66ch;
    max-width: calc(var(--gutter) + var(--measure) + 32px);
    margin: 0;
    padding-right: 32px;
  }
  .log .col {
    --gutter: 16px;
  }
  .banner-detail {
    font-size: 11.5px;
    opacity: 0.85;
  }
  .banner-detail summary {
    cursor: pointer;
  }
  .banner-detail code {
    display: block;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .banner {
    position: sticky;
    top: 0;
    z-index: 6;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin: 0 12px 8px;
    padding: 6px 8px 6px 12px;
    border-radius: var(--radius);
    background: var(--danger-soft);
    border: 1px solid color-mix(in srgb, var(--danger) 40%, transparent);
    color: var(--danger);
    font-size: 13px;
  }
  .status-hero {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding: 36px 24px 18px;
    font-size: 13px;
  }
  .status-hero h2 {
    margin: 14px 0 4px;
    font-weight: 300;
    letter-spacing: 0.3em;
  }
  .status-hero p {
    margin: 4px 0;
  }
  .older {
    display: flex;
    justify-content: center;
    padding: 6px 0 10px;
    font-size: 12px;
  }
  /* start of history (identity: the ridge; serif allowed here, a quiet moment) */
  .start {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 24px 0 8px;
    padding-left: var(--gutter);
    color: var(--fg-muted);
  }
  .log .start {
    padding-left: 16px;
  }
  .ridge {
    display: inline-flex;
    color: var(--fg-faint);
  }
  .ridge :global(svg) {
    width: 48px;
    height: 20px;
  }
  .start p {
    margin: 0;
    font-size: 13px;
  }
  .quiet {
    font-family: var(--font-display);
    font-size: 15px;
    color: var(--fg-dim);
  }
  .meta {
    font-size: 12.5px;
  }
  .empty {
    padding: 72px 24px 24px;
    text-align: center;
    font-size: 13px;
    color: var(--fg-dim);
  }
  .empty h2 {
    margin: 18px 0 6px;
    font-family: var(--font-display);
    font-size: var(--text-display, 26px);
    font-weight: 400;
    color: var(--fg);
  }
  .empty p {
    max-width: 52ch;
    margin: 4px auto;
  }
  .empty .hint {
    color: var(--fg-muted);
    font-size: 12.5px;
  }
  .ridge.big :global(svg) {
    width: 240px;
    height: 100px;
    stroke-width: 1;
  }
  .day {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 22px 0 4px;
    padding-left: var(--gutter);
    font-size: 12px;
    color: var(--fg-muted);
  }
  .log .day {
    padding: 0 16px;
  }
  .day::after,
  .unread-line::after,
  .unread-line::before {
    content: "";
    flex: 1;
    border-top: 1px solid var(--border);
  }
  /* calm P3: alpenglow, a sentence, never red */
  .unread-line {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 18px 0 2px;
    font-size: 12px;
    color: var(--accent);
  }
  .unread-line::before {
    flex: 0 0 calc(var(--gutter) - 10px);
  }
  .log .unread-line {
    padding: 0 16px;
  }
  .log .unread-line::before {
    flex: 0 0 auto;
    width: 0;
    display: none;
  }
  .unread-line::before,
  .unread-line::after {
    border-color: color-mix(in srgb, var(--accent) 55%, transparent);
  }
  .row {
    position: relative;
    transition: background var(--dur-clear, 700ms) var(--ease-drift, ease);
  }
  /* calm P3: a faint wash, fading once read (no margin bar: the selected line owns that) */
  .row.wash {
    background: linear-gradient(90deg, color-mix(in srgb, var(--accent) 6%, transparent), transparent 55%);
  }
  .letter .row.wash {
    background-position: calc(var(--gutter) - 12px) 0;
    background-repeat: no-repeat;
  }

  /* weather line (calm P5) */
  .weather {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    margin: 10px 0 2px;
    padding-left: var(--gutter);
    font-size: 12.5px;
    color: var(--fg-muted);
  }
  .log .weather {
    padding-left: 16px;
  }
  .weather-btn {
    display: contents;
    font: inherit;
    color: inherit;
  }
  .weather-btn {
    display: inline-flex;
    align-items: baseline;
    gap: 8px;
    min-height: 24px;
    padding: 0;
    border: 0;
    background: transparent;
    text-align: left;
    cursor: pointer;
  }
  .weather-btn:hover .w-text {
    color: var(--fg-dim);
  }
  .w-dot {
    width: 4px;
    height: 4px;
    border-radius: 50%;
    background: var(--fg-faint);
    transform: translateY(-2px);
  }
  .weather time,
  .seam time {
    font-size: var(--text-xs, 11px);
    color: var(--fg-muted);
  }
  .w-list {
    flex-basis: 100%;
    margin: 4px 0 0 12px;
    padding: 0;
    list-style: none;
  }
  .w-list li {
    padding: 1px 0;
  }

  /* seams (trust P2) */
  .seam {
    position: relative;
    display: grid;
    grid-template-columns: var(--gutter) 1fr;
    align-items: baseline;
    margin: 16px 0 8px;
    padding-top: 10px;
    border-top: 1px solid var(--border-strong);
    font-size: 13px;
  }
  .seam time {
    padding-right: 16px;
    text-align: right;
  }
  .log .seam {
    grid-template-columns: calc(var(--ts-col, 3.4em) + 16px) 1fr;
    padding-left: 16px;
  }
  .seam p {
    margin: 0;
  }
  .s-head {
    color: var(--fg);
  }
  .mark {
    display: inline-block;
    margin-right: 6px;
    padding: 0 8px;
    border-radius: 999px;
    border: 1px solid color-mix(in srgb, var(--sage) 50%, transparent);
    background: var(--sage-soft);
    color: var(--sage);
    font-size: 12px;
  }
  .mark:empty {
    display: none;
  }
  .out .mark {
    border-color: var(--border-strong);
    background: transparent;
    color: var(--fg-dim);
  }
  .settling .mark {
    border-style: dashed;
  }
  .s-after {
    margin-top: 2px !important;
    font-size: 12.5px;
    color: var(--fg-muted);
  }
  .origin {
    margin: 16px 0 12px var(--gutter);
    padding: 12px 16px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-lg, 11px);
    font-size: 13px;
    color: var(--fg-dim);
    max-width: var(--measure, 66ch);
  }
  .log .origin {
    margin-left: 16px;
  }
  .origin p {
    margin: 0;
  }
  .origin p + p {
    margin-top: 6px;
  }
  .origin b {
    color: var(--fg);
    font-weight: 600;
  }
  /* bots at work answering no shown message (SPEC §8.13): dim, one line, like weather */
  .activity-row {
    display: flex;
    align-items: center;
    min-height: 24px;
    margin: 6px 0 0;
    padding-left: var(--gutter);
    font-size: 12px;
    font-style: italic;
    color: var(--fg-muted);
    opacity: 0.85;
  }
  .log .activity-row {
    padding-left: 16px;
  }
  .activity-row > * {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .activity-link {
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .activity-link:hover {
    color: var(--fg);
    text-decoration: underline;
  }
  .tail {
    height: 8px;
  }
  .pane :global(.line.flash) {
    animation: flash 1.4s ease-out;
  }
  @keyframes flash {
    0%,
    30% {
      background: var(--accent-soft);
    }
  }
</style>
