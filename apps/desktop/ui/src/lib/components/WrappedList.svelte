<script lang="ts" generics="T">
  import type { Snippet } from "svelte";

  // Rows of any height, so all of them are drawn; the browser skips those out
  // of sight. For a list that may be very long there is VirtualList.
  let {
    items,
    row,
    label,
    tabindex,
  }: { items: T[]; row: Snippet<[T, number]>; label: string; tabindex?: number } = $props();

  let box: HTMLDivElement | undefined = $state();

  export function focus(): void {
    box?.focus();
  }

  export function scrollToIndex(index: number): void {
    box?.children[index]?.scrollIntoView?.({ block: "nearest" });
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="wrapped" bind:this={box} role="region" aria-label={label} {tabindex}>
  {#each items as item, i (i)}
    <div class="slot">{@render row(item, i)}</div>
  {/each}
</div>

<style>
  .wrapped {
    height: 100%;
    overflow-y: auto;
    overflow-x: hidden;
    contain: content;
  }
  .slot {
    min-height: 22px;
    content-visibility: auto;
    contain-intrinsic-size: auto 22px;
  }
</style>
