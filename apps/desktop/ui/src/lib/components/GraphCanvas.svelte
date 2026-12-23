<script module lang="ts">
  export { laneX } from "../graph";
</script>

<script lang="ts">
  import { laneX, ROW_HEIGHT } from "../graph";
  import type { Edge } from "../graph";
  import { theme } from "../theme.svelte";
  import type { HistoryRow } from "../types";

  let {
    rows,
    edges,
    start,
    end,
    width,
    rowHeight = ROW_HEIGHT,
    maxLanes = Number.POSITIVE_INFINITY,
  }: {
    rows: readonly HistoryRow[];
    /** `edges[i]` joins row i to row i + 1 (see `GraphLayout`). */
    edges: readonly Edge[][];
    /** Rendered window of the list, [start, end). */
    start: number;
    end: number;
    /** CSS width of the graph column. */
    width: number;
    rowHeight?: number;
    /** Lanes past this many are drawn in the last one, marked with "+". */
    maxLanes?: number;
  } = $props();

  /** Lane colours, cycled (Gate graph-lane-1..4); names read as strings. */
  const LANE_TOKENS = ["--graph-lane-1", "--graph-lane-2", "--graph-lane-3", "--graph-lane-4"] as const;
  const DOT_RADIUS = 5;
  const HEAD_RADIUS = 6;

  let canvas: HTMLCanvasElement | undefined = $state();

  const count = $derived(Math.max(0, end - start));

  function palette(el: HTMLCanvasElement): { lanes: string[]; ground: string; font: string } {
    const css = getComputedStyle(el);
    const fallback = css.color || "gray";
    const read = (token: string) => css.getPropertyValue(token).trim() || fallback;
    const family = css.getPropertyValue("--font-ui").trim() || "sans-serif";
    const size = css.getPropertyValue("--fs-xs").trim() || "11px";
    return { lanes: LANE_TOKENS.map(read), ground: read("--graph-ground"), font: `600 ${size} ${family}` };
  }

  function draw(el: HTMLCanvasElement): void {
    const dpr = window.devicePixelRatio || 1;
    const cssHeight = count * rowHeight;
    el.width = Math.round(width * dpr);
    el.height = Math.round(cssHeight * dpr);
    el.style.width = `${width}px`;
    el.style.height = `${cssHeight}px`;
    const ctx = el.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, cssHeight);
    const { lanes, ground, font } = palette(el);
    const colour = (lane: number) => lanes[lane % lanes.length];
    const mid = (i: number) => (i - start) * rowHeight + rowHeight / 2;
    const lastLane = Math.max(0, maxLanes - 1);
    const clamp = (lane: number) => Math.min(lane, lastLane);

    // Lines first (from the row above the window, so incoming lines show).
    ctx.lineWidth = 2;
    for (let i = Math.max(0, start - 1); i < Math.min(end, rows.length); i++) {
      const y0 = mid(i);
      const y1 = y0 + rowHeight;
      for (const e of edges[i] ?? []) {
        const x0 = laneX(clamp(e.from));
        const x1 = laneX(clamp(e.to));
        ctx.strokeStyle = colour(clamp(e.lane));
        ctx.beginPath();
        ctx.moveTo(x0, y0);
        if (x0 === x1) ctx.lineTo(x1, y1);
        else ctx.bezierCurveTo(x0, y0 + rowHeight / 2, x1, y0 + rowHeight / 2, x1, y1);
        ctx.stroke();
      }
    }

    // Then the dots on top; the checked-out tip is a ring.
    for (let i = start; i < Math.min(end, rows.length); i++) {
      const row = rows[i];
      const overflow = row.graph.column > lastLane;
      const x = laneX(clamp(row.graph.column));
      const y = mid(i);
      const c = colour(clamp(row.graph.column));
      const isHead = row.refs.some((r) => r.kind === "head");
      ctx.beginPath();
      if (isHead) {
        ctx.fillStyle = ground;
        ctx.strokeStyle = c;
        ctx.lineWidth = 2.5;
        ctx.arc(x, y, HEAD_RADIUS, 0, Math.PI * 2);
        ctx.fill();
        ctx.stroke();
        ctx.lineWidth = 2;
      } else {
        ctx.fillStyle = c;
        ctx.arc(x, y, DOT_RADIUS, 0, Math.PI * 2);
        ctx.fill();
      }
      if (overflow) {
        // The commit sits in a lane past the drawn ones.
        ctx.fillStyle = c;
        ctx.font = font;
        ctx.fillText("+", x + 8, y + 4);
      }
    }
  }

  $effect(() => {
    // Redraw whenever the window, the rows, their edges, the size or the theme change.
    void [rows, edges, start, end, width, rowHeight, theme.current];
    if (canvas) draw(canvas);
  });
</script>

<canvas bind:this={canvas} class="graph" aria-hidden="true"></canvas>

<style>
  .graph {
    position: absolute;
    top: 0;
    left: 20px;
    z-index: 1;
    pointer-events: none;
  }
</style>
