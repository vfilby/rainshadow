<!--
  rainshadow desktop (GUI.md §3–§6, REDESIGN §2). Layout: sidebar | title bar + messages +
  composer (or Catch-up) | right column: a thread when one is open. The dividers after the
  sidebar and before the thread drag (Splitter; widths kept in the GUI settings). Who can read lives on the Details sheet (⌘⇧L).
  Menu actions arrive from the native menu on "rainshadow://app"; the keymap (lib/state/shell.ts
  KEYS) is bound here too, matched on KeyboardEvent.code, for the browser and for keys the
  menu doesn't own (⌥A, ⌥⇥, ⌘1–9, F6).
-->
<script lang="ts">
  import { onMount } from "svelte";
  import CatchUp from "./components/CatchUp.svelte";
  import Composer from "./components/Composer.svelte";
  import DevOffline from "./components/DevOffline.svelte";
  import Dialogs from "./components/Dialogs.svelte";
  import FirstRun from "./components/FirstRun.svelte";
  import KeysSheet from "./components/KeysSheet.svelte";
  import MessageList from "./components/MessageList.svelte";
  import NickCard from "./components/NickCard.svelte";
  import OfflineBanner from "./components/OfflineBanner.svelte";
  import Setup from "./components/Setup.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import Splitter from "./components/Splitter.svelte";
  import StartupError from "./components/StartupError.svelte";
  import ThreadPanel from "./components/ThreadPanel.svelte";
  import Toasts from "./components/Toasts.svelte";
  import TopBar from "./components/TopBar.svelte";
  import Unlock from "./components/Unlock.svelte";
  import UpdateBanner from "./components/UpdateBanner.svelte";
  import { isTauri, type AppEventDto, type Backend, type MenuAction } from "./lib/api";
  import { AppState } from "./lib/state/app.svelte";
  import { provideApp } from "./lib/state/context";
  import { matchKey, type ShortcutAction } from "./lib/state/shell";
  import { applyPlatformClass, isMac, keys } from "./lib/platform";

  let { backend }: { backend: Backend } = $props();

  // svelte-ignore state_referenced_locally
  const app = new AppState(backend);
  provideApp(app);
  const shell = app.shell;
  // svelte-ignore state_referenced_locally
  const native = isTauri() && backend.kind === "tauri";
  /** Mock-only offline simulator, in dev with `?offline` or `?dev`. */
  // svelte-ignore state_referenced_locally
  const devOffline =
    backend.kind === "mock" &&
    import.meta.env.DEV &&
    typeof location !== "undefined" &&
    /[?&](offline|dev)\b/.test(location.search);
  if (typeof document !== "undefined" && isTauri()) document.documentElement.classList.add("tauri");
  // `mac` / `windows` / `linux` beside it (app.css keys the title-bar inset on `.tauri.mac`).
  applyPlatformClass();

  const cur = $derived(app.current);
  const curNet = $derived(cur && cur.dto.id.kind !== "status" ? cur.dto.id.network : null);

  function placeholder(): string {
    const id = cur?.dto.id;
    if (!id || id.kind === "status") return `/help for commands · ${keys("⌘K")} to jump`;
    if (id.kind === "network") return `${cur?.dto.title}: commands here (/join #chan, /nick, /network invite)`;
    return `Write to ${cur?.dto.title} · / for commands`;
  }

  function invite() {
    const network = curNet ?? app.networks[0]?.id;
    if (network && app.isOp(network)) return app.open({ kind: "invite", network });
    app.toast(network ? "only ops can invite to this network" : "create or join a network first");
  }

  function newChannel() {
    const network = curNet ?? app.networks[0]?.id;
    if (network) return app.open({ kind: "new_channel", network });
    app.toast("create or join a network first");
  }

  /** One place for menu actions (native menu) and their browser-shortcut equivalents. */
  function menu(action: MenuAction) {
    switch (action) {
      case "settings":
        return app.open({ kind: "settings" });
      case "new_network":
        return app.open({ kind: "create_network" });
      case "join_network":
        return app.open({ kind: "join_network" });
      case "invite":
        return invite();
      case "new_channel":
        return newChannel();
      case "toggle_nicklist":
        return shell.toggleWho();
      case "toggle_msgids":
        app.showIds = !app.showIds;
        return;
      case "toggle_density":
        return app.toggleDensity();
      case "theme_system":
        return void app.updateSettings({ theme: "system" });
      case "theme_dark":
        return void app.updateSettings({ theme: "dark" });
      case "theme_light":
        return void app.updateSettings({ theme: "light" });
      case "zoom_in":
        return app.zoom(1);
      case "zoom_out":
        return app.zoom(-1);
      case "zoom_reset":
        return app.zoom(0);
      case "status_buffer":
        return void shell.go("status");
      case "catch_up":
        return void shell.showCatchUp();
      case "quick_switcher":
        return app.open({ kind: "switcher" });
      case "keys_sheet":
        return app.open({ kind: "keys" });
      case "prev_buffer":
        return void shell.back();
      case "next_buffer":
        return void shell.forward();
      case "next_unread":
        return void shell.nextForYou();
      case "prev_unread":
        return app.nextUnread(-1);
      case "find":
        return app.open({ kind: "search", scope: "buffer" });
      case "search_all":
        return app.open({ kind: "search", scope: "all" });
      case "check_for_updates":
        return void app.checkForUpdates();
      case "quit":
        return app.requestQuit();
    }
  }

  function onAppEvent(e: AppEventDto) {
    if (e.type === "menu") menuOnce(e.action);
    else if (e.type === "open_buffer") {
      app.close();
      app.goTo(e.buffer);
    } else if (e.type === "update_available") app.setUpdate(e.update);
    else if (e.type === "update_checked") app.setUpdateCheck(e.check);
  }

  onMount(() => {
    let off: (() => void) | undefined;
    let offClose: (() => void) | undefined;
    void app.init();
    void backend.onAppEvent(onAppEvent).then((u) => (off = u));
    if (native) {
      // The window's close button (and ⌘W) quits: while history for a newly linked device is
      // still going out, hold the window and ask first (issue #1). `/quit` and ⌘Q come
      // through `requestQuit` too.
      void import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) =>
          getCurrentWindow().onCloseRequested((ev) => {
            if (app.historyOwed.length === 0) return;
            ev.preventDefault();
            app.open({ kind: "quit" });
          }),
        )
        .then((u) => (offClose = u))
        .catch(() => {});
    }
    return () => {
      off?.();
      offClose?.();
      app.destroy();
    };
  });

  /**
   * Shortcuts the native menu owns (it sends them as menu actions instead). On macOS the
   * webview never sees those keydowns. On Windows and Linux the menu lives inside the window
   * and the keydown can reach the webview as well as (or instead of) the accelerator, so there
   * the webview acts on it too and `menuOnce` drops the second arrival of the same action.
   */
  const MENU_OWNED = new Set<ShortcutAction["kind"]>([
    "palette",
    "catch_up",
    "back",
    "forward",
    "who_can_read",
    "density",
    "msgids",
    "find",
    "search_all",
    "keys",
    "settings",
    "new_network",
    "join_network",
    "invite",
    "new_channel",
    "zoom_in",
    "zoom_out",
  ]);

  /** The same action from the menu and the webview within this many ms is one keypress. */
  const DEDUPE_MS = 400;
  const lastMenu = new Map<MenuAction, number>();
  function menuOnce(action: MenuAction) {
    if (native && !isMac()) {
      const now = performance.now();
      const last = lastMenu.get(action);
      lastMenu.set(action, now);
      if (last !== undefined && now - last < DEDUPE_MS) return;
    }
    menu(action);
  }

  /** F6 / ⇧F6: sidebar → messages → composer. */
  function cycleRegion(back: boolean) {
    const regions = [
      document.querySelector<HTMLElement>("[data-region=sidebar]"),
      document.querySelector<HTMLElement>("[data-region=catchup]") ?? document.querySelector<HTMLElement>("[data-testid=messages]"),
      document.querySelector<HTMLElement>("[data-testid=composer]"),
    ].filter((x): x is HTMLElement => !!x);
    if (regions.length === 0) return;
    const at = regions.findIndex((r) => r.contains(document.activeElement));
    const next = regions[(at + (back ? -1 : 1) + regions.length) % regions.length]!;
    const target =
      next.matches("textarea, input")
        ? next
        : (next.querySelector<HTMLElement>("[aria-current=page], [tabindex='0'], button, textarea") ?? next);
    if (target === next && !next.hasAttribute("tabindex")) next.tabIndex = -1;
    target.focus();
  }

  function run(a: ShortcutAction) {
    switch (a.kind) {
      case "palette":
        return menuOnce("quick_switcher");
      case "catch_up":
        return menuOnce("catch_up");
      case "buffer":
        app.close();
        return void shell.goNumber(a.n);
      case "back":
        return menuOnce("prev_buffer");
      case "forward":
        return menuOnce("next_buffer");
      case "next_for_you":
        app.close();
        return void shell.nextForYou();
      case "previous_buffer":
        return void shell.previousBuffer();
      case "regions":
        return cycleRegion(a.back);
      case "arrange":
        return void app.moveHere(a.up);
      case "who_can_read":
        return menuOnce("toggle_nicklist");
      case "density":
        return menuOnce("toggle_density");
      case "msgids":
        return menuOnce("toggle_msgids");
      case "find":
        return menuOnce("find");
      case "search_all":
        return menuOnce("search_all");
      case "keys":
        return menuOnce("keys_sheet");
      case "settings":
        return menuOnce("settings");
      case "new_network":
        return menuOnce("new_network");
      case "join_network":
        return menuOnce("join_network");
      case "invite":
        return menuOnce("invite");
      case "new_channel":
        return menuOnce("new_channel");
      case "zoom_in":
        return menuOnce("zoom_in");
      case "zoom_out":
        return menuOnce("zoom_out");
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && !e.defaultPrevented) {
      if (app.dialog) app.requestClose();
      else if (shell.nickCard) shell.nickCard = null;
      else if (app.thread) app.closeThread();
      else if (shell.sidebarOverlay) shell.sidebarOverlay = false;
      return;
    }
    if (e.defaultPrevented) return;
    // ⌥↑ / ⌥↓ select a line (keys P3), from anywhere; the list and composer handle it themselves
    // when they have focus. Arrows always act, even with text in the composer.
    if (e.altKey && !e.metaKey && !e.ctrlKey && (e.code === "ArrowUp" || e.code === "ArrowDown")) {
      if (app.dialog || shell.inCatchUp || !app.current) return;
      e.preventDefault();
      app.requestSelect(e.code === "ArrowUp" ? -1 : 1);
      return;
    }
    const field = (e.target as HTMLElement | null)?.closest?.("input, textarea") as HTMLInputElement | HTMLTextAreaElement | null;
    const a = matchKey(e, !!field && field.value.length > 0);
    if (!a) return;
    // The menu bar sends these as rainshadow://app actions. Its Zoom In is ⌘=; ⌘⇧= (⌘+ on a US
    // keyboard) never reaches it, so the webview acts on that one itself.
    if (native && isMac() && MENU_OWNED.has(a.kind) && !(a.kind === "zoom_in" && e.shiftKey)) return;
    // a sheet is open: only navigation closes it and moves (and text size works anywhere);
    // the rest stays inside the sheet
    if (app.dialog && !["buffer", "catch_up", "next_for_you", "previous_buffer", "palette", "keys", "zoom_in", "zoom_out"].includes(a.kind)) return;
    e.preventDefault();
    run(a);
  }
</script>

<svelte:window {onkeydown} onfocus={() => app.setWindowFocused(true)} onblur={() => app.setWindowFocused(false)} />

{#if app.fatal}
  <StartupError message={app.fatal} fatal />
{:else if app.startupError}
  <StartupError message={app.startupError} />
{:else if app.needsSetup}
  <Setup />
{:else if app.locked}
  <Unlock />
{:else if !app.ready}
  <div class="loading dim" aria-busy="true" data-tauri-drag-region>opening rainshadow…</div>
{:else if app.firstRun}
  <FirstRun />
{:else}
  <div class="window">
    <OfflineBanner />
    <UpdateBanner />
    <div class="shell" class:overlay-open={shell.sidebarOverlay} data-testid="shell" data-backend={backend.kind}>
      <Sidebar />
      <Splitter panel="sidebar_width" label="Sidebar width" />
      {#if shell.sidebarOverlay}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div class="scrim" onclick={() => (shell.sidebarOverlay = false)}></div>
      {/if}
      <section class="center" aria-label={shell.inCatchUp ? "Catch-up" : "Conversation"}>
        {#if shell.inCatchUp}
          <CatchUp />
        {:else}
          <TopBar />
          {#if cur}
            <!-- keyed by the view itself: a renamed channel keeps its pane (and scroll) -->
            {#key cur}
              <MessageList view={cur} />
            {/key}
            <Composer buffer={cur.dto.id} main placeholder={placeholder()} />
          {/if}
        {/if}
      </section>
      {#if app.thread && !shell.inCatchUp}
        <Splitter panel="thread_width" label="Thread column width" />
        <div class="right thread-col" data-testid="right-column">
          <ThreadPanel thread={app.thread} />
        </div>
      {/if}
    </div>
  </div>
{/if}

<Dialogs />
{#if app.dialog?.kind === "keys"}<KeysSheet />{/if}
{#if shell.nickCard}{#key shell.nickCard}<NickCard />{/key}{/if}
<Toasts />
<!-- Connection changes, said once (never the countdown; REDESIGN §8, audit A5). -->
<div class="sr-only" role="status" aria-live="polite" data-testid="announcer">{shell.announcement}</div>
{#if devOffline && app.ready}<DevOffline />{/if}

<style>
  .window {
    height: 100%;
    display: flex;
    flex-direction: column;
    container: window / inline-size;
  }
  .shell {
    position: relative;
    flex: 1;
    display: flex;
    min-height: 0;
  }
  .center {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-chat);
  }
  .right {
    flex: none;
    width: var(--right-w);
    min-width: 0;
    display: flex;
    flex-direction: column;
    border-left: 1px solid var(--border);
    background: var(--bg);
    animation: fade-in var(--dur-base) var(--ease-settle);
  }
  .right.thread-col {
    width: var(--thread-w);
    background: var(--bg-chat);
  }
  .right > :global(*) {
    flex: 1;
    min-height: 0;
  }
  .scrim {
    position: absolute;
    inset: 0;
    z-index: 30;
    background: var(--scrim);
  }
  .loading {
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  /* Responsive (audit A3): the right column gives way first, then the sidebar becomes an
     overlay. A thread still opens on narrow windows, over the conversation. */
  @container window (max-width: 1100px) {
    .right.thread-col {
      width: min(var(--thread-w), 46cqi);
    }
  }
  @container window (max-width: 899px) {
    .right:not(.thread-col),
    .shell > :global(.splitter[data-testid="splitter-thread_width"]) {
      display: none;
    }
    .right.thread-col {
      position: absolute;
      z-index: 25;
      top: 0;
      right: 0;
      bottom: 0;
      width: min(var(--thread-w), 92cqi);
      box-shadow: var(--shadow);
    }
  }
  @container window (max-width: 699px) {
    .shell > :global(.splitter[data-testid="splitter-sidebar_width"]) {
      display: none;
    }
    .shell > :global(.sidebar) {
      position: absolute;
      z-index: 40;
      top: 0;
      bottom: 0;
      left: 0;
      transform: translateX(-100%);
      visibility: hidden;
      transition:
        transform var(--dur-base) var(--ease-settle),
        visibility var(--dur-base);
    }
    .shell.overlay-open > :global(.sidebar) {
      transform: none;
      visibility: visible;
      box-shadow: var(--shadow);
    }
  }
</style>
