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
