<!-- What stands before a channel's name: `#`, or for a secret channel (not listed; only members
     know it exists) the lock, drawn in its place in the same colour. The parent sets the font
     and colour as it would for `#`. The lock is sized in em to the `#` glyph's ink (about
     0.71em tall, sitting on the baseline, centred where `#` is) and takes about its advance,
     so names line up with the `#` rows in any font size. Pass `label` where nothing else
     tells screen readers the kind. -->
<script lang="ts">
  import Icon from "./Icon.svelte";

  let { secret, label }: { secret: boolean; label?: string } = $props();
</script>

{#if secret}<span class="lock" title="secret channel: not listed; only members know it exists"
    ><Icon name="lock" {label} /></span
  >{:else}#{/if}

<style>
  /* The sprite's lock spans y 3–13.5 and x 3.5–12.5 of 16 (plus half its 1.5 stroke): at
     0.95em its ink is ~0.71em tall and ends on the baseline at -0.1em. */
  .lock :global(svg.icon) {
    width: 0.95em;
    height: 0.95em;
    vertical-align: -0.1em;
    margin: 0 -0.1em 0 -0.16em;
  }
</style>
