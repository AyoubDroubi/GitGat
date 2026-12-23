// Graph geometry for the History list: lane positions and the edges drawn
// between consecutive rows, rebuilt from the backend's per-row lanes
// (`GraphView`, the output of `barrage_core::graph::layout`).

import type { HistoryRow } from "./types";

/** History row height in px (list rows are 44 px). */
export const ROW_HEIGHT = 44;
/** x of lane 0 inside the graph column. */
export const LANE_X0 = 20;
/** Distance between lanes. */
export const LANE_GAP = 24;

/** Centre x of `column` inside the graph canvas. */
export function laneX(column: number): number {
  return LANE_X0 + LANE_GAP * column;
}

/**
 * One line from a row's centre to the next row's: it leaves lane `from` (the
 * dot's column when it starts at the commit) and arrives in lane `to` (the
 * next commit's column when it ends at that dot). `lane` picks the colour:
 * the outer of the two, so a branch keeps its colour when it forks off and
 * when it merges back.
 */
export interface Edge {
  from: number;
  to: number;
  lane: number;
}

/**
 * Edges between rows, built incrementally as pages arrive. `edges[i]` joins
 * row `i` to row `i + 1`; for the last loaded row the lanes still open (parents
 * not loaded yet) run straight down and are recomputed on the next append.
 */
export class GraphLayout {
  edges: Edge[][] = [];
  /** Commit each lane waits for after the last appended row. */
  private lanes: (string | null)[] = [];
  /** Lanes the last row's parents occupy (lines that start at its dot). */
  private parentLanes = new Set<number>();
  /** Lanes that were already running past the last row (pass-through lines). */
  private carried = new Set<number>();
  private last: HistoryRow | null = null;

  reset(): void {
    this.edges = [];
    this.lanes = [];
    this.parentLanes = new Set();
    this.carried = new Set();
    this.last = null;
  }

  append(rows: readonly HistoryRow[]): void {
    for (const row of rows) {
      if (this.last) this.edges[this.edges.length - 1] = this.between(this.last, row);
      this.advance(row);
      this.last = row;
      this.edges.push(this.between(row, null));
    }
  }

  /** Edges from `prev` (whose lanes are `this.lanes`) to `next`. */
  private between(prev: HistoryRow, next: HistoryRow | null): Edge[] {
    const out: Edge[] = [];
    this.lanes.forEach((target, lane) => {
      if (target === null) return;
      const to = next && target === next.id ? next.graph.column : lane;
      if (this.carried.has(lane)) out.push({ from: lane, to, lane: Math.max(lane, to) });
      if (this.parentLanes.has(lane)) {
        const from = prev.graph.column;
        out.push({ from, to, lane: Math.max(from, to) });
      }
    });
    return out;
  }

  /** Lane state after `row`, mirroring `barrage_core::graph::layout`. */
  private advance(row: HistoryRow): void {
    const lanes = this.lanes;
    this.carried = new Set();
    lanes.forEach((target, lane) => {
      if (target !== null && target !== row.id) this.carried.add(lane);
    });
    for (let i = 0; i < lanes.length; i++) if (lanes[i] === row.id) lanes[i] = null;
    while (lanes.length <= row.graph.column) lanes.push(null);
    lanes[row.graph.column] = null;
    this.parentLanes = new Set();
    row.parents.forEach((parent, k) => {
      const lane = row.graph.parentColumns[k];
      if (lane === undefined) return;
      while (lanes.length <= lane) lanes.push(null);
      lanes[lane] = parent;
      this.parentLanes.add(lane);
    });
    while (lanes.length > 0 && lanes[lanes.length - 1] === null) lanes.pop();
  }
}
