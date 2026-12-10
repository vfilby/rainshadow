<!-- One icon from the bundled sprite (src/assets/icons.svg; identity P3): 16 px grid, 1.5 px
     stroke, currentColor. Inlined, so it needs no network fetch and no CSP exception.
     Decorative by default (aria-hidden); pass `label` when the icon is the only content. -->
<script lang="ts" module>
  import sprite from "../assets/icons.svg?raw";

  const symbols = new Map<string, string>();
  for (const m of sprite.matchAll(/<symbol id="i-([\w-]+)" viewBox="[^"]*">([\s\S]*?)<\/symbol>/g)) {
    symbols.set(m[1]!, m[2]!);
  }

  export type IconName =
    | "search"
    | "plus"
    | "person-plus"
    | "tune"
    | "envelope"
    | "members"
    | "lock"
    | "clip"
    | "file"
    | "reply"
    | "thread"
    | "react"
    | "edit"
    | "unread"
    | "close"
    | "more"
    | "chevron"
    | "cloud"
    | "rain"
    | "moon"
    | "failed"
    | "ridge"
    | "check"
    | "bell"
    | "keyboard"
    | "eye"
    | "dawn"
    | "back"
    | "forward"
    | "retry"
    | "info"
    | "link"
    | "sidebar"
    | "follow"
    | "at"
    | "play"
    | "pause";

  /** Every icon the sprite defines (tests check the type and the sprite agree). */
  export const iconNames = (): string[] => [...symbols.keys()];
</script>

<script lang="ts">
  let {
    name,
    size = 16,
    label,
    class: cls = "",
  }: { name: IconName; size?: number; label?: string; class?: string } = $props();
</script>

<svg
  class="icon {cls}"
  width={size}
  height={size}
  viewBox="0 0 16 16"
  fill="none"
  stroke="currentColor"
  stroke-width="1.5"
  stroke-linecap="round"
  stroke-linejoin="round"
  role={label ? "img" : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : "true"}
  focusable="false"
  data-icon={name}
>
  <!-- eslint-disable-next-line svelte/no-at-html-tags -- the bundled sprite, not user input -->
  {@html symbols.get(name) ?? ""}
</svg>

<style>
  .icon {
    flex: none;
    display: inline-block;
    vertical-align: -0.2em;
  }
</style>
