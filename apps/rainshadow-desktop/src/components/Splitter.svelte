<!--
  A draggable divider between two columns of the shell (App.svelte): after the sidebar and
  before the thread column. It takes no room of its own: its 9px hit area sits over the
  border between the panels. Dragging sets the panel's CSS variable live; letting go saves the
  width to the GUI settings (`sidebar_width` / `thread_width`). Double-click goes back to the
  default; ← → (16px), Home and End work from the keyboard (a window splitter, like the
  nick-column grip in MessageList).
-->
<script lang="ts">
  import { applySettings, CENTER_MIN, clampPanelWidth, PANELS, panelWidthAfterDrag, type PanelKey } from "../lib/state/settings";
  import { useApp } from "../lib/state/context";

  let {
    panel,
    label,
  }: {
    panel: PanelKey;
    /** The panel's name for assistive tech ("Sidebar width"). */
    label: string;
  } = $props();

  const app = useApp();
  const spec = $derived(PANELS[panel]);
  /** The sidebar grows when its divider moves right; the thread column when it moves left. */
  const grows = $derived<1 | -1>(panel === "sidebar_width" ? 1 : -1);

  let el = $state<HTMLElement | null>(null);
  /** The width while dragging (the saved setting otherwise). */
  let live = $state<number | null>(null);
  let drag: { x: number; start: number; room: number } | null = null;
  const width = $derived(live ?? app.settings[panel]);

  /** How wide this panel may get before the conversation column drops below CENTER_MIN. */
  function room(): number {
    const shell = el?.parentElement;
    if (!shell) return Infinity;
    // everything in the shell but the conversation and this panel (the other panel, mostly)
    const own = panel === "sidebar_width" ? "sidebar" : "thread-col";
    const skip = ["center", "scrim", "splitter", own];
    const taken = [...shell.children]
      .filter((c) => c !== el && !skip.some((k) => c.classList.contains(k)))
      .reduce((n, c) => n + c.getBoundingClientRect().width, 0);
    return shell.getBoundingClientRect().width - taken - CENTER_MIN;
  }

  function set(w: number, save: boolean) {
    live = save ? null : w;
    if (save) {
      if (w !== app.settings[panel]) void app.updateSettings({ [panel]: w });
      else applySettings(app.settings); // undo a live preview that landed where it started
    } else document.documentElement.style.setProperty(spec.cssVar, `${w}px`);
  }
  function down(e: PointerEvent) {
    if (e.button !== 0 || !el) return;
    e.preventDefault();
    drag = { x: e.clientX, start: app.settings[panel], room: room() };
    el.setPointerCapture(e.pointerId);
    document.body.style.cursor = "col-resize";
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    set(panelWidthAfterDrag(panel, drag.start, e.clientX - drag.x, grows, drag.room), false);
  }
  function up(e: PointerEvent) {
    if (!drag) return;
    const w = panelWidthAfterDrag(panel, drag.start, e.clientX - drag.x, grows, drag.room);
    drag = null;
    document.body.style.cursor = "";
    set(w, true);
  }
  function key(e: KeyboardEvent) {
    const cur = app.settings[panel];
    // arrows follow the divider: → moves it right, whichever side grows
    const next =
      e.key === "ArrowLeft" ? cur - 16 * grows
      : e.key === "ArrowRight" ? cur + 16 * grows
      : e.key === "Home" ? spec.min
      : e.key === "End" ? spec.max
      : null;
    if (next === null) return;
    e.preventDefault();
    set(clampPanelWidth(panel, next, room()), true);
  }
</script>

<!-- A window splitter: role=separator with a value is interactive by the ARIA pattern. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="splitter"
  class:dragging={live !== null}
  role="separator"
  aria-orientation="vertical"
  aria-label={label}
  aria-valuenow={width}
  aria-valuemin={spec.min}
  aria-valuemax={spec.max}
  aria-valuetext="{width} pixels"
  title="Drag to resize"
  tabindex="0"
  data-testid="splitter-{panel}"
  bind:this={el}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
  ondblclick={() => set(spec.def, true)}
  onkeydown={key}
></div>

<style>
  /* A 9px hit area over the border between the two panels, taking no room of its own
     (the negative margins give back its width). */
  .splitter {
    position: relative;
    flex: none;
    width: 9px;
    margin: 0 -4px 0 -5px;
    z-index: 20;
    cursor: col-resize;
    touch-action: none;
    outline: none;
  }
  .splitter::after {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: 4px;
    width: 2px;
    background: var(--accent);
    opacity: 0;
    transition: opacity var(--dur-quick, 110ms) var(--ease-settle, ease);
    pointer-events: none;
  }
  .splitter:hover::after,
  .splitter:focus-visible::after {
    opacity: 0.35;
  }
  .splitter.dragging::after {
    opacity: 0.7;
  }
</style>
