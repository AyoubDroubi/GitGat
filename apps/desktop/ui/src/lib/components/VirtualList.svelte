<script module lang="ts">
  /** What the list needs of its items: an array, or a window over rows that live elsewhere. */
  export interface Rows<T> {
    readonly length: number;
    slice(start: number, end: number): readonly T[];
  }
</script>

<script lang="ts" generics="T">
  import type { Snippet } from "svelte";
  import { onMount } from "svelte";

  let {
    items,
    rowHeight,
    keyOf,
    overscan = 6,
    row,
    overlay,
    onrange,
    initialScrollTop = 0,
    onscrolled,
    label,
    role = "region",
    horizontal = false,
    tabindex,
    class: className = "",
  }: {
    items: Rows<T>;
    /** Fixed height of every row in px. */
    rowHeight: number;
    /** Names a row, so that it keeps its element (and the focus) when it moves. Without it, elements belong to positions. */
    keyOf?: (item: T) => string;
    /** Extra rows rendered above and below the viewport. */
    overscan?: number;
    row: Snippet<[T, number]>;
    /** Drawn once per window, behind nothing: gets the rendered [start, end). */
    overlay?: Snippet<[number, number]>;
    /** Called with the fully or partly visible rows [first, last) on scroll and resize. */
    onrange?: (first: number, last: number) => void;
    /** Scroll offset applied on mount (a screen shown again). */
    initialScrollTop?: number;
    /** Called with the scroll offset after every scroll. */
    onscrolled?: (top: number) => void;
    /** Accessible name of the scroll region. */
    label?: string;
    /** `treegrid` when the rows are `role="row"`; it then tells its full row count. */
    role?: "region" | "treegrid";
    /** Rows keep their natural width and the list scrolls sideways. */
    horizontal?: boolean;
    /** Makes the scroll region itself focusable (keyboard scrolling). */
    tabindex?: number;
    class?: string;
  } = $props();

  /** Fallback viewport height before layout (and in jsdom). */
  const FALLBACK_HEIGHT = 800;

  let viewport: HTMLDivElement | undefined = $state();
  let scrollTop = $state(0);
  let height = $state(0);

  const visibleHeight = $derived(height > 0 ? height : FALLBACK_HEIGHT);
  const start = $derived(Math.max(0, Math.floor(scrollTop / rowHeight) - overscan));
  const end = $derived(
    Math.min(items.length, Math.ceil((scrollTop + visibleHeight) / rowHeight) + overscan),
  );
  const slice = $derived(items.slice(start, end));
  const firstVisible = $derived(Math.min(items.length, Math.floor(scrollTop / rowHeight)));
  const lastVisible = $derived(Math.min(items.length, Math.ceil((scrollTop + visibleHeight) / rowHeight)));

  $effect(() => {
    // Also re-reported when items grow, so a caller paging in more rows
    // keeps going while the end is still in view.
    void items.length;
    onrange?.(firstVisible, lastVisible);
  });

  onMount(() => {
    if (!viewport) return;
    height = viewport.clientHeight;
    if (initialScrollTop > 0) {
      viewport.scrollTop = initialScrollTop;
      scrollTop = viewport.scrollTop;
    }
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      if (viewport) height = viewport.clientHeight;
    });
    ro.observe(viewport);
    return () => ro.disconnect();
  });

  /** Focuses the scroll region (when it has a tabindex). */
  export function focus(): void {
    viewport?.focus();
  }

  /** Scrolls the minimum needed so row `index` is fully visible. */
  export function scrollToIndex(index: number): void {
    if (!viewport) return;
    const top = index * rowHeight;
    const bottom = top + rowHeight;
    if (top < viewport.scrollTop) viewport.scrollTop = top;
    else if (bottom > viewport.scrollTop + visibleHeight) viewport.scrollTop = bottom - visibleHeight;
    scrollTop = viewport.scrollTop;
  }
</script>

<!-- A focusable scroll region lets keyboard users scroll long diffs. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  class={["viewport", horizontal && "horizontal", className]}
  bind:this={viewport}
  onscroll={() => {
    if (!viewport) return;
    scrollTop = viewport.scrollTop;
    onscrolled?.(scrollTop);
  }}
  {role}
  aria-rowcount={role === "treegrid" ? items.length : undefined}
  aria-label={label}
  {tabindex}
>
  <div class="spacer" style:height="{items.length * rowHeight}px">
    <div class="window" style:transform="translateY({start * rowHeight}px)">
      {@render overlay?.(start, end)}
      {#each slice as item, i (keyOf ? keyOf(item) : start + i)}
        <div class="slot" style:height="{rowHeight}px">
          {@render row(item, start + i)}
        </div>
      {/each}
    </div>
  </div>
</div>

<style>
  .viewport {
    overflow-y: auto;
    overflow-x: hidden;
    /* The parent sizes the list; it fills it. */
    height: 100%;
    min-height: 0;
    position: relative;
    contain: content;
  }
  .spacer {
    position: relative;
    width: 100%;
  }
  .window {
    position: absolute;
    inset: 0 0 auto 0;
  }
  .horizontal {
    overflow-x: auto;
  }
  .horizontal .window {
    right: auto;
    min-width: 100%;
    width: max-content;
  }
</style>
