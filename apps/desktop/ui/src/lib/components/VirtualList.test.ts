import { render } from "@testing-library/svelte";
import { createRawSnippet } from "svelte";
import { describe, expect, it } from "vitest";
import VirtualList from "./VirtualList.svelte";

const row = createRawSnippet((item: () => unknown) => ({
  render: () => `<div class="item">${String(item())}</div>`,
}));

describe("VirtualList", () => {
  it("renders only a window of a long list", () => {
    const items = Array.from({ length: 10_000 }, (_, i) => `row ${i}`);
    const { container } = render(VirtualList, { items, rowHeight: 22, overscan: 4, row });
    const rendered = container.querySelectorAll(".item").length;
    expect(rendered).toBeGreaterThan(0);
    expect(rendered).toBeLessThan(200);
    const spacer = container.querySelector<HTMLElement>(".spacer");
    expect(spacer?.style.height).toBe(`${10_000 * 22}px`);
  });

  it("renders every row of a short list", () => {
    const items = ["a", "b", "c"];
    const { container } = render(VirtualList, { items, rowHeight: 44, row });
    expect(container.querySelectorAll(".item")).toHaveLength(3);
  });
});

describe("VirtualList window", () => {
  it("renders only the visible rows plus overscan for 10,000 items at 44 px", () => {
    const items = Array.from({ length: 10_000 }, (_, i) => `row ${i}`);
    const { container } = render(VirtualList, { items, rowHeight: 44, overscan: 10, row });
    // jsdom has no layout: the fallback viewport is 800 px = 19 rows.
    const rendered = container.querySelectorAll(".item").length;
    expect(rendered).toBe(Math.ceil(800 / 44) + 10);
    expect(container.querySelector<HTMLElement>(".spacer")?.style.height).toBe(`${10_000 * 44}px`);
  });

  it("reports the visible range and renders the overlay for the window", () => {
    const items = Array.from({ length: 500 }, (_, i) => i);
    const ranges: [number, number][] = [];
    const overlay = createRawSnippet((s: () => number, e: () => number) => ({
      render: () => `<canvas data-start="${s()}" data-end="${e()}"></canvas>`,
    }));
    const { container } = render(VirtualList, {
      items,
      rowHeight: 44,
      overscan: 10,
      row,
      overlay,
      onrange: (first: number, last: number) => ranges.push([first, last]),
    });
    const canvas = container.querySelector("canvas");
    expect(canvas?.dataset.start).toBe("0");
    expect(canvas?.dataset.end).toBe(String(Math.ceil(800 / 44) + 10));
    expect(ranges.at(-1)).toEqual([0, Math.ceil(800 / 44)]);
  });
});
