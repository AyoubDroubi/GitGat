import { render } from "@testing-library/svelte";
import { flushSync } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GraphLayout } from "../graph";
import { theme } from "../theme.svelte";
import type { HistoryRow } from "../types";
import GraphCanvas, { laneX } from "./GraphCanvas.svelte";

interface Call {
  op: string;
  args: number[];
  style?: string;
}

let calls: Call[];

function fakeContext(): CanvasRenderingContext2D {
  const ctx: Record<string, unknown> = { fillStyle: "", strokeStyle: "", lineWidth: 1 };
  for (const op of ["clearRect", "beginPath", "moveTo", "lineTo", "bezierCurveTo", "stroke", "fill", "setTransform", "fillText"]) {
    ctx[op] = (...args: number[]) => calls.push({ op, args });
  }
  ctx.arc = (...args: number[]) => calls.push({ op: "arc", args, style: String(ctx.fillStyle) });
  return ctx as unknown as CanvasRenderingContext2D;
}

function row(i: number, column: number, head = false): HistoryRow {
  return {
    id: `c${i}`,
    shortId: `c${i}`,
    parents: [`c${i + 1}`],
    summary: "s",
    authorName: "A",
    time: 0,
    refs: head ? [{ name: "main", kind: "head" }] : [],
    graph: { column, parentColumns: [column], width: column + 1 },
  };
}

describe("GraphCanvas", () => {
  beforeEach(() => {
    calls = [];
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
      () => fakeContext() as unknown as ReturnType<HTMLCanvasElement["getContext"]>,
    );
  });
  afterEach(() => {
    vi.restoreAllMocks();
    Object.defineProperty(window, "devicePixelRatio", { value: 1, configurable: true });
  });

  it("maps columns to x = 20 + 24 * column", () => {
    expect(laneX(0)).toBe(20);
    expect(laneX(1)).toBe(44);
    expect(laneX(4)).toBe(116);
  });

  it("draws one dot per visible row at its lane x, row-centred", () => {
    const rows = [row(0, 0, true), row(1, 1), row(2, 2), row(3, 0)];
    const layout = new GraphLayout();
    layout.append(rows);
    render(GraphCanvas, { rows, edges: layout.edges, start: 1, end: 4, width: 120, rowHeight: 44 });
    const dots = calls.filter((c) => c.op === "arc").map((c) => [c.args[0], c.args[1], c.args[2]]);
    expect(dots).toEqual([
      [44, 22, 5],
      [68, 66, 5],
      [20, 110, 5],
    ]);
  });

  it("draws the HEAD tip as a ring and scales for devicePixelRatio", () => {
    Object.defineProperty(window, "devicePixelRatio", { value: 2, configurable: true });
    const rows = [row(0, 0, true), row(1, 0)];
    const layout = new GraphLayout();
    layout.append(rows);
    const { container } = render(GraphCanvas, { rows, edges: layout.edges, start: 0, end: 2, width: 120, rowHeight: 44 });
    const canvas = container.querySelector("canvas")!;
    expect(canvas.width).toBe(240);
    expect(canvas.height).toBe(2 * 44 * 2);
    expect(canvas.style.width).toBe("120px");
    expect(calls.find((c) => c.op === "setTransform")?.args).toEqual([2, 0, 0, 2, 0, 0]);
    const ring = calls.find((c) => c.op === "arc")!;
    expect(ring.args[2]).toBe(6);
  });
});

describe("GraphCanvas lane overflow", () => {
  beforeEach(() => {
    calls = [];
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
      () => fakeContext() as unknown as ReturnType<HTMLCanvasElement["getContext"]>,
    );
  });
  afterEach(() => vi.restoreAllMocks());

  it("clamps dots past the last lane to it with a + marker", () => {
    const rows = [row(0, 12)];
    const layout = new GraphLayout();
    layout.append(rows);
    render(GraphCanvas, { rows, edges: layout.edges, start: 0, end: 1, width: 236, maxLanes: 9 });
    const dot = calls.find((c) => c.op === "arc")!;
    expect(dot.args[0]).toBe(laneX(8));
    expect(calls.some((c) => c.op === "fillText")).toBe(true);
  });
});

describe("GraphCanvas theme", () => {
  beforeEach(() => {
    calls = [];
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
      () => fakeContext() as unknown as ReturnType<HTMLCanvasElement["getContext"]>,
    );
    theme.apply("dark");
  });
  afterEach(() => {
    vi.restoreAllMocks();
    theme.apply("dark");
  });

  it("redraws (recolours the lanes) when the theme changes", () => {
    const rows = [row(0, 0), row(1, 1)];
    const layout = new GraphLayout();
    layout.append(rows);
    render(GraphCanvas, { rows, edges: layout.edges, start: 0, end: 2, width: 120 });
    const before = calls.filter((c) => c.op === "clearRect").length;
    expect(before).toBe(1);
    theme.apply("light");
    flushSync();
    expect(calls.filter((c) => c.op === "clearRect")).toHaveLength(2);
  });
});
