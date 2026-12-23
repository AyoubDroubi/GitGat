import { describe, expect, it } from "vitest";
import { GraphLayout, laneX } from "./graph";
import type { HistoryRow } from "./types";

function row(id: string, parents: string[], column: number, parentColumns: number[], width: number): HistoryRow {
  return {
    id,
    shortId: id.slice(0, 7),
    parents,
    summary: id,
    authorName: "A",
    time: 0,
    refs: [],
    graph: { column, parentColumns, width },
  };
}

describe("laneX", () => {
  it("is 20 + 24 per column", () => {
    expect([0, 1, 2, 3].map(laneX)).toEqual([20, 44, 68, 92]);
  });
});

describe("GraphLayout", () => {
  // m = merge(a, b); a -> base; b -> base (barrage_core layout output).
  const rows = [
    row("m", ["a", "b"], 0, [0, 1], 2),
    row("a", ["base"], 0, [0], 2),
    row("b", ["base"], 1, [0], 2),
    row("base", [], 0, [], 1),
  ];

  it("draws pass-through, branch-out and converging edges between rows", () => {
    const g = new GraphLayout();
    g.append(rows);
    // m -> a straight in lane 0, m -> b curves out to lane 1.
    expect(g.edges[0]).toEqual([
      { from: 0, to: 0, lane: 0 },
      { from: 0, to: 1, lane: 1 },
    ]);
    // a -> base continues in lane 0; b passes through lane 1.
    expect(g.edges[1]).toEqual([
      { from: 0, to: 0, lane: 0 },
      { from: 1, to: 1, lane: 1 },
    ]);
    // a's line passes b's row into base; b curves into lane 0 (b's colour).
    expect(g.edges[2]).toEqual([
      { from: 0, to: 0, lane: 0 },
      { from: 1, to: 0, lane: 1 },
    ]);
    expect(g.edges[3]).toEqual([]);
  });

  it("gives the same edges when rows arrive in pages", () => {
    const whole = new GraphLayout();
    whole.append(rows);
    const paged = new GraphLayout();
    paged.append(rows.slice(0, 1));
    // An open lane at the end of a page runs straight down until more loads.
    expect(paged.edges[0]).toEqual([
      { from: 0, to: 0, lane: 0 },
      { from: 0, to: 1, lane: 1 },
    ]);
    paged.append(rows.slice(1, 3));
    paged.append(rows.slice(3));
    expect(paged.edges).toEqual(whole.edges);
  });
});
