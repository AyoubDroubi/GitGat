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

describe("history refresh keeps what was loaded", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    history.reset();
  });

  it("reloads every loaded row in one request and keeps the selection by id", async () => {
    await history.load();
    await history.loadMore();
    history.select(150);
    const id = history.selected!.id;
    mockCalls.length = 0;
    await history.refresh();
    expect(history.rows).toHaveLength(200);
    expect(history.selected?.id).toBe(id);
    expect(history.selectedIndex).toBe(150);
    expect(mockCalls.filter((c) => c.command === "history_page").map((c) => c.args)).toEqual([
      { skip: 0, limit: 200 },
    ]);
  });

  it("loads the files of the selected commit", async () => {
    await history.load();
    history.select(1);
    await history.filesReady();
    expect(history.files?.files.map((f) => f.path)).toContain("Content/AI/BT_ArcherPatrol.uasset");
    expect(mockCalls.some((c) => c.command === "commit_files" && c.args.id === history.rows[1].id)).toBe(true);
  });
});

describe("history refresh and a selection made meanwhile", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    history.reset();
  });

  it("keeps the commit the user selected while the refresh was loading", async () => {
    const { holdMock } = await import("../mock");
    await history.load();
    history.select(2);
    const release = holdMock("history_page");
    const refreshing = history.refresh();
    history.select(7);
    const picked = history.selected!.id;
    release();
    await refreshing;
    expect(history.selected?.id).toBe(picked);
    expect(history.selectedIndex).toBe(7);
  });
});

describe("history after the tips moved", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    history.reset();
  });

  it("refetches from the top when the tips signature changed instead of appending", async () => {
    const { mockOutsideCommit } = await import("../mock");
    await history.load();
    history.select(3);
    const id = history.selected!.id;
    mockOutsideCommit("made in a terminal");
    mockCalls.length = 0;
    await history.loadMore();
    const pages = mockCalls.filter((c) => c.command === "history_page").map((c) => c.args);
    expect(pages[pages.length - 1].skip).toBe(0);
    expect(history.rows[0].summary).toBe("made in a terminal");
    expect(history.rows).toHaveLength(200);
    // The selection follows its commit, now one row lower.
    expect(history.selected?.id).toBe(id);
    expect(history.selectedIndex).toBe(4);
  });

  it("revalidate reloads only when the signature changed", async () => {
    const { mockOutsideCommit } = await import("../mock");
    await history.load();
    mockCalls.length = 0;
    await history.revalidate();
    expect(history.rows[0].summary).not.toBe("outside");
    const before = mockCalls.filter((c) => c.command === "history_page").length;
    expect(before).toBe(1);
    mockOutsideCommit("outside");
    await history.revalidate();
    expect(history.rows[0].summary).toBe("outside");
  });
});
