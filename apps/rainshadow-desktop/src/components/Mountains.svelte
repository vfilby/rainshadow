<!-- The app mark (assets/rainshadow.svg: rain on the windward side of a range, a clear moonlit lee). -->
<script lang="ts">
  import artUrl from "$assets/rainshadow.svg";

  let { size = 96, label = "rainshadow" }: { size?: number; label?: string } = $props();
</script>

<img src={artUrl} alt={label} width={size} height={size} draggable="false" />

<style>
  img {
    display: block;
    user-select: none;
    filter: drop-shadow(0 10px 30px rgba(0, 0, 0, 0.35));
  }
</style>
