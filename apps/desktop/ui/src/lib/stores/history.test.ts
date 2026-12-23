import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, mockCalls, resetMock } from "../mock";
import { HISTORY_PAGE, history } from "./history.svelte";
import { repo } from "./repo.svelte";

describe("history store", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    history.reset();
    mockCalls.length = 0;
  });

  it("loads pages of 100 and appends the next page", async () => {
    await history.load();
    expect(HISTORY_PAGE).toBe(100);
    expect(history.rows).toHaveLength(100);
    expect(history.hasMore).toBe(true);
    expect(history.layout.edges).toHaveLength(100);
    await history.loadMore();
    expect(history.rows).toHaveLength(200);
    const pages = mockCalls.filter((c) => c.command === "history_page").map((c) => c.args);
    expect(pages).toEqual([
      { skip: 0, limit: 100 },
      { skip: 100, limit: 100 },
    ]);
  });

  it("does not request the same page twice while one is loading", async () => {
    await history.load();
    mockCalls.length = 0;
    await Promise.all([history.loadMore(), history.loadMore()]);
    expect(mockCalls.filter((c) => c.command === "history_page")).toHaveLength(1);
  });

  it("moves the selection and keeps it by id across a refresh", async () => {
    await history.load();
    history.select(0);
    history.move(1);
    const id = history.selected?.id;
    expect(history.selectedIndex).toBe(1);
    await history.refresh();
    expect(history.selected?.id).toBe(id);
  });

  it("asks for the next page when the visible range is within two viewports of the end", async () => {
    await history.load();
    mockCalls.length = 0;
    await history.onRange(10, 30);
    expect(mockCalls.filter((c) => c.command === "history_page")).toHaveLength(0);
    await history.onRange(50, 70);
    expect(mockCalls.filter((c) => c.command === "history_page")).toHaveLength(1);
  });

  it("shows the first-page error in place instead of loading forever", async () => {
    const { failMock } = await import("../mock");
    failMock("history_page", { kind: "gix", message: "object not found" });
    await history.load();
    expect(history.error).toBe("object not found");
    expect(history.loading).toBe(false);
  });
});
