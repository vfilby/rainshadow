<!-- A buffer's title as text (For you rows, Catch-up cards): a secret channel's `#` becomes the
     lock (`Sigil`), which tells screen readers "secret channel"; anything else is the title. -->
<script lang="ts">
  import { bufferKey, type BufferRef } from "../lib/api";
  import { useApp } from "../lib/state/context";
  import Sigil from "./Sigil.svelte";

  let { buffer, title }: { buffer: BufferRef; title: string } = $props();
  const app = useApp();
  const secret = $derived(buffer.kind === "channel" && !!app.view(bufferKey(buffer))?.dto.closed);
</script>

{#if secret}<Sigil secret label="secret channel" />{title.replace(/^#/, "")}{:else}{title}{/if}
