<script module lang="ts">
  import { ICONS, type IconNode } from "../icons";

  export type IconName = keyof typeof ICONS | "logo";
</script>

<script lang="ts">
  let { name, size = 16 }: { name: IconName; size?: number } = $props();

  // Gate's own mark keeps its own grid. Everything else is Lucide.
  const shapes = $derived<IconNode | null>(name === "logo" ? null : ICONS[name]);
</script>

<svg
  width={size}
  height={size}
  viewBox={shapes ? "0 0 24 24" : "0 0 16 16"}
  fill="none"
  stroke="currentColor"
  stroke-width={shapes ? "2" : "1.5"}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  focusable="false"
>
  {#if shapes}
    {#each shapes as [tag, attributes], i (i)}
      <svelte:element this={tag} xmlns="http://www.w3.org/2000/svg" {...attributes} />
    {/each}
  {:else}
    <circle cx="5.5" cy="3.5" r="1.5" />
    <circle cx="5.5" cy="12.5" r="1.5" />
    <circle cx="11" cy="6.5" r="1.5" />
    <path d="M5.5 5v6M11 8c0 2.2-3 2.6-5.5 3.2" />
  {/if}
</svg>
