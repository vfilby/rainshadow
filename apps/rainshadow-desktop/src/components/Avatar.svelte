<!--
  A member's avatar (SPEC §8.14): their picture, round and cropped to fill, or the default orca
  (assets/avatar-orca.svg, viewBox 0 0 64 64) on a disc tinted by their member ID (lib/avatar.ts,
  the same rule as iOS and Android). Decorative: the nick beside it says who it is.
-->
<script lang="ts">
  import { avatarTint, avatarUrl, cachedAvatarUrl } from "../lib/avatar";
  import { useApp } from "../lib/state/context";

  let {
    id,
    avatar = null,
    size = 32,
  }: {
    /** The member ID (tints the default). Without one (they left, a webhook), the nick. */
    id: string;
    /** The picture's content ID, or null for the default. */
    avatar?: string | null;
    /** px, or any CSS length (e.g. "1.2em"). */
    size?: number | string;
  } = $props();

  const app = useApp();
  const tint = $derived(avatarTint(id));
  const px = $derived(typeof size === "number" ? `${size}px` : size);

  let url = $state<string | null>(null);
  let failed = $state(false);
  $effect.pre(() => {
    const want = avatar;
    url = want ? cachedAvatarUrl(want) : null;
    failed = false;
    if (!want || url) return;
    let live = true;
    void avatarUrl(app.backend, want).then((u) => {
      if (live) url = u;
    });
    return () => {
      live = false;
    };
  });
</script>

<span class="avatar" style:width={px} style:height={px} aria-hidden="true" data-testid="avatar" data-avatar={avatar && url && !failed ? "picture" : "default"}>
  {#if avatar && url && !failed}
    <img src={url} alt="" draggable="false" onerror={() => (failed = true)} />
  {:else}
    <svg viewBox="0 0 64 64" width="100%" height="100%" focusable="false">
      <circle cx="32" cy="32" r="32" fill={tint} />
      <g fill="#1b1f2a">
        <path d="M14 36 C 11 33 8 30 4 29 C 5.5 32.5 6.5 35.5 5.5 40.5 C 8.5 38.5 11.5 37.5 14 37.5 Z" />
        <path d="M12 36 C 18 28 32 24.5 45 26.5 C 52.5 27.8 58 31.5 58 35.5 C 58 39.5 51 42.5 42 42.5 C 31 42.5 20 40.5 12 37.5 Z" />
        <path d="M28.5 27 C 29.5 21 29.5 15 28 9 C 33.5 13 38.5 20 42 26 Z" />
        <path d="M38.5 41.5 C 37.5 45.5 35.5 48.5 32 51 C 37.5 50.5 41.5 47 43.5 42 Z" />
      </g>
      <g fill="#f4f1ea">
        <ellipse cx="46.5" cy="30.4" rx="4.6" ry="2.1" transform="rotate(-10 46.5 30.4)" />
        <path d="M30 41.2 C 40 41.6 51 40.6 57.6 36.8 C 56.4 40.4 50 42.4 42 42.5 C 37 42.5 33 42 30 41.2 Z" />
        <path d="M26 29 C 30 27.6 35 27.3 40 28 C 35 28.7 30.5 29.5 26 30.8 Z" opacity="0.55" />
      </g>
    </svg>
  {/if}
</span>

<style>
  .avatar {
    display: inline-block;
    flex: none;
    overflow: hidden;
    border-radius: 50%;
    line-height: 0;
    vertical-align: middle;
    user-select: none;
  }
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  svg {
    display: block;
  }
</style>
