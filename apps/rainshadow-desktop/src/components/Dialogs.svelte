<!-- Renders the open dialog (app.dialog). -->
<script lang="ts">
  import type { DialogState } from "../lib/state/app.svelte";
  import { useApp } from "../lib/state/context";
  import Details from "./dialogs/Details.svelte";
  import DeviceLinkDialog from "./dialogs/DeviceLinkDialog.svelte";
  import DevDialog from "./dialogs/DevDialog.svelte";
  import DirectoryDialog from "./dialogs/DirectoryDialog.svelte";
  import HookLinkDialog from "./dialogs/HookLinkDialog.svelte";
  import InviteDialog from "./dialogs/InviteDialog.svelte";
  import InviteToChannelDialog from "./dialogs/InviteToChannelDialog.svelte";
  import MiscDialogs from "./dialogs/MiscDialogs.svelte";
  import NewChannelDialog from "./dialogs/NewChannelDialog.svelte";
  import PrivacySheet from "./dialogs/PrivacySheet.svelte";
  import QuickSwitcher from "./dialogs/QuickSwitcher.svelte";
  import RecoveryKeyDialog from "./dialogs/RecoveryKeyDialog.svelte";
  import RecoveryLinkDialog from "./dialogs/RecoveryLinkDialog.svelte";
  import SearchDialog from "./dialogs/SearchDialog.svelte";
  import SettingsDialog from "./dialogs/SettingsDialog.svelte";

  const app = useApp();
  // Props come from the last open dialog, so an async step that finishes in a closing sheet
  // still reads its own channel/network instead of a null dialog.
  let last: DialogState | null = null;
  const d = $derived.by(() => (app.dialog ? (last = app.dialog) : last));
</script>

{#if app.dialog && d}
  {#key d}
    {#if d.kind === "invite" && d.network}
      <InviteDialog network={d.network} initial={d.value === "list" ? "list" : "who"} mintFor={d.nick} />
    {:else if d.kind === "new_channel" && d.network}
      <NewChannelDialog network={d.network} initial={d.value ?? ""} />
    {:else if d.kind === "directory" && d.network}
      <DirectoryDialog network={d.network} />
    {:else if d.kind === "invite_to_channel" && d.channel?.kind === "channel"}
      <InviteToChannelDialog channel={d.channel} />
    {:else if d.kind === "channel_settings" && d.channel?.kind === "channel"}
      <!-- the old entry point: Details opens on its Settings tab -->
      <Details buffer={d.channel} initial="settings" />
    {:else if d.kind === "details" && d.channel && d.channel.kind !== "status"}
      <Details buffer={d.channel} initial={d.value ?? "who"} />
    {:else if d.kind === "privacy" && (d.network ?? app.networks[0]?.id)}
      <PrivacySheet network={(d.network ?? app.networks[0]?.id)!} initial={d.value ?? "server"} />
    {:else if d.kind === "dev" && d.network}
      <DevDialog network={d.network} />
    {:else if d.kind === "device_link" && d.network && d.link}
      <DeviceLinkDialog network={d.network} initial={d.link} />
    {:else if d.kind === "recovery_key" && d.value}
      <RecoveryKeyDialog key={d.value} rotated={d.flag ?? false} />
    {:else if d.kind === "recovery_link" && d.network && d.nick && d.link}
      <RecoveryLinkDialog network={d.network} nick={d.nick} link={d.link} />
    {:else if d.kind === "hook_link" && d.channel && d.value && d.link}
      <HookLinkDialog channel={d.channel} name={d.value} link={d.link} fresh={d.flag ?? false} />
    {:else if d.kind === "settings"}
      <SettingsDialog section={d.value ?? null} />
    {:else if d.kind === "switcher"}
      <QuickSwitcher initial={d.value ?? ""} />
    {:else if d.kind === "search"}
      <SearchDialog initial={d.value ?? ""} scope={d.scope ?? "buffer"} />
    {:else}
      <MiscDialogs />
    {/if}
  {/key}
{/if}
