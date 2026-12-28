<script module lang="ts">
  /** The pane that has a width of its own never takes more of the row. */
  const MOST = 0.6;
  const STEP = 16;
</script>

<script lang="ts">
  /**
   * The border between two panes, one of which has a width: drag it, or move
   * it with the arrow keys. A double click or Enter gives the first width back.
   */
  let {
    label,
    value,
    min,
    pane,
    onchange,
  }: {
    label: string;
    /** Width in pixels; `null`: the one of the style sheet. */
    value: number | null;
    min: number;
    /** Where the pane with the width is, seen from the border. */
    pane: "before" | "after";
    onchange: (value: number | null) => void;
  } = $props();

  let border: HTMLElement;
  let drag = $state<{ x: number; width: number; before: number | null } | null>(null);

  const now = () => {
    const sized = pane === "before" ? border.previousElementSibling : border.nextElementSibling;
    return sized?.getBoundingClientRect().width ?? min;
  };

  function set(width: number) {
    const row = border.parentElement?.getBoundingClientRect().width ?? 0;
    onchange(Math.round(Math.max(min, Math.min(width, row * MOST))));
  }

  const towards = (pixels: number) => (pane === "before" ? pixels : -pixels);

  function start(e: PointerEvent) {
    if (e.button !== 0) return;
    border.setPointerCapture?.(e.pointerId);
    drag = { x: e.clientX, width: now(), before: value };
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "ArrowLeft") set(now() + towards(-STEP));
    else if (e.key === "ArrowRight") set(now() + towards(STEP));
    else if (e.key === "Enter") onchange(null);
    else if (e.key === "Escape" && drag) {
      onchange(drag.before);
      drag = null;
    } else return;
    e.preventDefault();
    // The lists beside it use the same keys.
    e.stopPropagation();
  }
</script>

<!-- A separator that can be moved is a control: it takes the focus. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  bind:this={border}
  class={["splitter", drag && "dragging"]}
  role="separator"
  tabindex="0"
  aria-orientation="vertical"
  aria-label={label}
  aria-valuemin={min}
  aria-valuenow={value ?? min}
  title="Drag to change the width. Double click for the first width."
  onpointerdown={start}
  onpointermove={(e) => drag && set(drag.width + towards(e.clientX - drag.x))}
  onpointerup={() => (drag = null)}
  onpointercancel={() => (drag = null)}
  ondblclick={() => onchange(null)}
  {onkeydown}
></div>

<style>
  /* Wider than the line it shows, so that the pointer finds it. */
  .splitter {
    position: relative;
    z-index: 1;
    flex: none;
    width: 7px;
    margin: 0 -3px;
    cursor: col-resize;
    touch-action: none;
  }
  .splitter::after {
    content: "";
    position: absolute;
    inset: 0 2px;
  }
  .splitter:hover::after,
  .splitter:focus-visible::after,
  .dragging::after {
    background: var(--volt-text);
  }
  .splitter:focus-visible {
    outline: none;
  }
</style>
