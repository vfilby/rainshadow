<!-- The raven (assets/raven.svg: raven on a branch before a pale moon). -->
<script lang="ts">
  import ravenUrl from "$assets/raven.svg";

  let { size = 96, label = "rainshadow raven" }: { size?: number; label?: string } = $props();
</script>

<img src={ravenUrl} alt={label} width={size} height={size} draggable="false" />

<style>
  img {
    display: block;
    user-select: none;
    filter: drop-shadow(0 10px 30px rgba(0, 0, 0, 0.35));
  }
</style>
