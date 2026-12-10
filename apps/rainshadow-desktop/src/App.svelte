<!--
  rainshadow desktop (GUI.md §3–§6). Layout: sidebar | topic bar + messages + composer |
  nicklist or thread panel. Menu actions arrive from the native menu on "rainshadow://app";
  in a plain browser (MockBackend) the same shortcuts are bound here instead.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import Composer from "./components/Composer.svelte";
  import DevOffline from "./components/DevOffline.svelte";
  import Dialogs from "./components/Dialogs.svelte";
  import FirstRun from "./components/FirstRun.svelte";
  import MessageList from "./components/MessageList.svelte";
  import OfflineBanner from "./components/OfflineBanner.svelte";
  import NickList from "./components/NickList.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import StartupError from "./components/StartupError.svelte";
  import ThreadPanel from "./components/ThreadPanel.svelte";
  import Toasts from "./components/Toasts.svelte";
  import TopBar from "./components/TopBar.svelte";
  import Unlock from "./components/Unlock.svelte";
  import { bufferKey, isTauri, type AppEventDto, type Backend, type MenuAction } from "./lib/api";
  import { AppState } from "./lib/state/app.svelte";
  import { provideApp } from "./lib/state/context";

  let { backend }: { backend: Backend } = $props();

  // svelte-ignore state_referenced_locally
  const app = new AppState(backend);
  provideApp(app);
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

  const cur = $derived(app.current);
  const curNet = $derived(cur && cur.dto.id.kind !== "status" ? cur.dto.id.network : null);

  function placeholder(): string {
    const id = cur?.dto.id;
    if (!id || id.kind === "status") return "/help for commands · ⌘K to jump";
    if (id.kind === "network") return `${cur?.dto.title}: commands here (/join #chan, /nick, /network invite)`;
    const queued = app.networkOffline(id.network) ? " · offline: sends are queued" : "";
    if (id.kind === "query") return `message ${cur?.dto.title}${queued}`;
    return `message ${cur?.dto.title}${queued || " · / for commands"}`;
  }

  /** One place for menu actions (native menu) and their browser-shortcut equivalents. */
  function menu(action: MenuAction) {
    const network = curNet ?? app.networks[0]?.id;
    switch (action) {
      case "settings":
        return app.open({ kind: "settings" });
      case "new_network":
        return app.open({ kind: "create_network" });
      case "join_network":
        return app.open({ kind: "join_network" });
      case "invite":
        if (network && app.isOp(network)) return app.open({ kind: "invite", network });
        return app.toast(network ? "only ops can invite to this network" : "create or join a network first");
      case "new_channel":
        if (network) return app.open({ kind: "new_channel", network });
        return app.toast("create or join a network first");
      case "toggle_nicklist":
        app.showNicklist = !app.showNicklist;
        return;
      case "toggle_msgids":
        app.showIds = !app.showIds;
        return;
      case "theme_system":
        return void app.updateSettings({ theme: "system" });
      case "theme_dark":
        return void app.updateSettings({ theme: "dark" });
      case "theme_light":
        return void app.updateSettings({ theme: "light" });
      case "status_buffer":
        app.close();
        return void app.switchTo("status");
      case "quick_switcher":
        return app.open({ kind: "switcher" });
      case "prev_buffer":
        return app.step(-1);
      case "next_buffer":
        return app.step(1);
      case "next_unread":
        return app.nextUnread(1);
      case "prev_unread":
        return app.nextUnread(-1);
      case "find":
        return app.open({ kind: "search" });
    }
  }

  function onAppEvent(e: AppEventDto) {
    if (e.type === "menu") menu(e.action);
    else if (e.type === "open_buffer") {
      app.close();
      app.goTo(e.buffer);
    }
  }

  onMount(() => {
    let off: (() => void) | undefined;
    void app.init();
    void backend.onAppEvent(onAppEvent).then((u) => (off = u));
    return () => {
      off?.();
      app.destroy();
    };
  });

  function onkeydown(e: KeyboardEvent) {
    const mod = e.metaKey || e.ctrlKey;
    // ⌘1..9 and Esc are always ours (the native menu doesn't own them).
    if (mod && !e.shiftKey && !e.altKey && /^[1-9]$/.test(e.key)) {
      const b = app.order[Number(e.key) - 1];
      if (b) {
        e.preventDefault();
        app.close();
        void app.switchTo(bufferKey(b.dto.id));
      }
      return;
    }
    if (e.key === "Escape" && !e.defaultPrevented) {
      if (app.dialog) app.close();
      else if (app.thread) app.closeThread();
      return;
    }
    if (native) return; // the menu bar owns the rest and sends rainshadow://app actions
    let action: MenuAction | null = null;
    if (mod && !e.altKey) {
      const k = e.key.toLowerCase();
      if (k === "k") action = "quick_switcher";
      else if (k === ",") action = "settings";
      else if (k === "n" && !e.shiftKey) action = "new_network";
      else if (k === "j") action = "join_network";
      else if (k === "i") action = "invite";
      else if (k === "t") action = "new_channel";
      else if (k === "f") action = "find";
      else if (k === "l" && e.shiftKey) action = "toggle_nicklist";
      else if (k === "m" && e.shiftKey) action = "toggle_msgids";
      else if (k === "0") action = "status_buffer";
      else if (e.key === "[") action = "prev_buffer";
      else if (e.key === "]") action = "next_buffer";
    } else if (e.altKey && !mod && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
      action = e.key === "ArrowUp" ? "prev_unread" : "next_unread";
    }
    if (action) {
      e.preventDefault();
      menu(action);
    }
  }
</script>

<svelte:window {onkeydown} onfocus={() => app.setWindowFocused(true)} onblur={() => app.setWindowFocused(false)} />

{#if app.fatal}
  <StartupError message={app.fatal} fatal />
{:else if app.startupError}
  <StartupError message={app.startupError} />
{:else if app.locked}
  <Unlock />
{:else if !app.ready}
  <div class="loading dim" aria-busy="true" data-tauri-drag-region>opening rainshadow…</div>
{:else if app.firstRun}
  <FirstRun />
{:else}
  <div class="window">
  <OfflineBanner />
  <div class="shell" data-testid="shell" data-backend={backend.kind}>
    <Sidebar />
    <section class="center">
      <TopBar />
      {#if cur}
        <!-- keyed by the view itself: a renamed channel keeps its pane (and scroll) -->
        {#key cur}
          <MessageList view={cur} />
        {/key}
        <Composer buffer={cur.dto.id} main placeholder={placeholder()} />
      {/if}
    </section>
    {#if app.thread}
      <ThreadPanel thread={app.thread} />
    {:else if app.showNicklist && cur && cur.dto.id.kind !== "status"}
      <NickList buffer={cur.dto.id} />
    {/if}
  </div>
  </div>
{/if}

<Dialogs />
<Toasts />
{#if devOffline && app.ready}<DevOffline />{/if}

<style>
  .window {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  .shell {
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
  .loading {
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
  }
</style>
