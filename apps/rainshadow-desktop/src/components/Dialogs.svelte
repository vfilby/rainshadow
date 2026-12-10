<!-- Renders the open dialog (app.dialog). -->
<script lang="ts">
  import { useApp } from "../lib/state/context";
  import ChannelSettingsDialog from "./dialogs/ChannelSettingsDialog.svelte";
  import DevDialog from "./dialogs/DevDialog.svelte";
  import DirectoryDialog from "./dialogs/DirectoryDialog.svelte";
  import InviteDialog from "./dialogs/InviteDialog.svelte";
  import InviteToChannelDialog from "./dialogs/InviteToChannelDialog.svelte";
  import MiscDialogs from "./dialogs/MiscDialogs.svelte";
  import NewChannelDialog from "./dialogs/NewChannelDialog.svelte";
  import QuickSwitcher from "./dialogs/QuickSwitcher.svelte";
  import SearchDialog from "./dialogs/SearchDialog.svelte";
  import SettingsDialog from "./dialogs/SettingsDialog.svelte";

  const app = useApp();
  const d = $derived(app.dialog);
</script>

{#if d}
  {#key d}
    {#if d.kind === "invite" && d.network}
      <InviteDialog network={d.network} />
    {:else if d.kind === "new_channel" && d.network}
      <NewChannelDialog network={d.network} initial={d.value ?? ""} />
    {:else if d.kind === "directory" && d.network}
      <DirectoryDialog network={d.network} />
    {:else if d.kind === "invite_to_channel" && d.channel?.kind === "channel"}
      <InviteToChannelDialog channel={d.channel} />
    {:else if d.kind === "channel_settings" && d.channel?.kind === "channel"}
      <ChannelSettingsDialog channel={d.channel} />
    {:else if d.kind === "dev" && d.network}
      <DevDialog network={d.network} />
    {:else if d.kind === "settings"}
      <SettingsDialog />
    {:else if d.kind === "switcher"}
      <QuickSwitcher initial={d.value ?? ""} />
    {:else if d.kind === "search"}
      <SearchDialog initial={d.value ?? ""} />
    {:else}
      <MiscDialogs />
    {/if}
  {/key}
{/if}
