import { beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_ROOT, failMock, holdMock, mockCalls, mockEditFile, resetMock } from "../mock";
import { toasts } from "./toast.svelte";
import type { StatusView } from "../types";
import { changes } from "./changes.svelte";
import { repo } from "./repo.svelte";

const tick = () => new Promise<void>((r) => setTimeout(r, 0));

function view(root: string, generation: number, n: number): StatusView {
  return {
    root,
    generation,
    unfinished: null,
    merging: null,
    lfsMissing: false,
    unfinishedError: null,
    lockability: { state: "ok" },
    entries: Array.from({ length: n }, (_, i) => ({
      path: `f${i}.txt`,
      staged: null,
      unstaged: "M",
      conflicted: false,
      renamedFrom: null,
      lockable: false,
      headOid: null,
      indexOid: null,
      worktreeStamp: null,
    })),
  };
}

describe("changes store", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("groups staged and unstaged entries from the fixture", () => {
    expect(changes.staged.map((e) => e.path)).toEqual([
      "Content/Maps/L_HeroLevel.umap",
      "Content/Blueprints/BP_HeroDoor.uasset",
    ]);
    expect(changes.unstaged).toHaveLength(5);
  });

  it("drops a view older than the current generation", () => {
    const current = changes.view!;
    expect(changes.accept(view(current.root, current.generation - 1, 1))).toBe(false);
    expect(changes.view).toBe(current);
    expect(changes.accept(view(current.root, current.generation, 2))).toBe(true);
    expect(changes.view?.entries).toHaveLength(2);
  });

  it("drops a view of another repository", () => {
    const current = changes.view!;
    expect(changes.accept(view("D:\\Other", current.generation + 5, 1))).toBe(false);
    expect(changes.view).toBe(current);
  });

  it("follows a file to the staged side after staging it", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await changes.stage(["Config/DefaultEngine.ini"]);
    expect(changes.selected).toEqual({ path: "Config/DefaultEngine.ini", side: "staged" });
  });

  it("filter narrows both sections", () => {
    changes.filter = "docs/";
    expect(changes.staged).toHaveLength(0);
    expect(changes.unstaged.map((e) => e.path)).toEqual([
      "Docs/OldIntro.txt",
      "Docs/Levels/مستوى_الكهف.md",
    ]);
    changes.filter = "";
  });
});

describe("changes store diff reloads", () => {
  beforeEach(async () => {
    resetMock();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("a watcher refresh does not re-fetch an unlimited diff", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await changes.showFullDiff();
    expect(changes.diffFull).toBe(true);
    mockCalls.length = 0;
    await changes.refresh();
    await Promise.resolve();
    expect(mockCalls.filter((c) => c.command === "file_diff" && c.args.full === true)).toHaveLength(0);
    expect(changes.diffFull).toBe(true);
  });

  it("editing a file whose letters stay M reloads its diff", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await changes.showFullDiff();
    mockCalls.length = 0;
    mockEditFile("Config/DefaultEngine.ini");
    await changes.refresh();
    expect(changes.entry({ path: "Config/DefaultEngine.ini", side: "unstaged" })?.unstaged).toBe("M");
    await vi.waitFor(() =>
      expect(mockCalls.some((c) => c.command === "file_diff" && c.args.full === false)).toBe(true),
    );
    expect(changes.diffFull).toBe(false);
  });

  it("staging part of a file changes the index oid and reloads the full staged diff capped", async () => {
    changes.select({ path: "Content/Maps/L_HeroLevel.umap", side: "staged" });
    await changes.showFullDiff();
    mockCalls.length = 0;
    mockEditFile("Content/Maps/L_HeroLevel.umap", { index: true });
    await changes.refresh();
    await vi.waitFor(() =>
      expect(mockCalls.some((c) => c.command === "file_diff" && c.args.full === false)).toBe(true),
    );
  });

  it("a refresh while a full diff is loading keeps that full load (review fix)", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await vi.waitFor(() => expect(changes.diff?.path).toBe("Config/DefaultEngine.ini"));
    await vi.waitFor(() => expect(changes.diffLoading).toBe(false));
    await tick();
    const release = holdMock("file_diff");
    mockCalls.length = 0;
    const full = changes.showFullDiff();
    await changes.refresh();
    await changes.refresh();
    release();
    await full;
    await tick();
    expect(changes.diffFull).toBe(true);
    expect(changes.diff).not.toBeNull();
    expect(mockCalls.filter((c) => c.command === "file_diff").map((c) => c.args.full)).toEqual([true]);
  });

  it("a refresh during a full load reloads capped when the entry changed", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await vi.waitFor(() => expect(changes.diff?.path).toBe("Config/DefaultEngine.ini"));
    await vi.waitFor(() => expect(changes.diffLoading).toBe(false));
    await tick();
    const release = holdMock("file_diff");
    mockCalls.length = 0;
    const full = changes.showFullDiff();
    mockEditFile("Config/DefaultEngine.ini");
    await changes.refresh();
    release();
    await full;
    await vi.waitFor(() => expect(changes.diffLoading).toBe(false));
    const calls = mockCalls.filter((c) => c.command === "file_diff").map((c) => c.args.full);
    expect(calls).toContain(true);
    expect(calls.at(-1)).toBe(false);
    expect(changes.diffFull).toBe(false);
  });

  it("a background capped reload does not flag diffLoading (no button flicker)", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await vi.waitFor(() => expect(changes.diff).not.toBeNull());
    const release = holdMock("file_diff");
    await changes.refresh();
    expect(mockCalls.some((c) => c.command === "file_diff")).toBe(true);
    expect(changes.diffLoading).toBe(false);
    release();
  });

  it("a new HEAD blob (letters unchanged) reloads a full diff capped", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await changes.showFullDiff();
    mockCalls.length = 0;
    mockEditFile("Config/DefaultEngine.ini", { head: true });
    await changes.refresh();
    await vi.waitFor(() =>
      expect(mockCalls.some((c) => c.command === "file_diff" && c.args.full === false)).toBe(true),
    );
    expect(changes.diffFull).toBe(false);
  });

  it("a changed entry reloads the diff capped", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await changes.showFullDiff();
    mockCalls.length = 0;
    await changes.stage(["Config/DefaultEngine.ini"]);
    await vi.waitFor(() =>
      expect(mockCalls.some((c) => c.command === "file_diff" && c.args.full === false)).toBe(true),
    );
    expect(mockCalls.some((c) => c.command === "file_diff" && c.args.full === true)).toBe(false);
    expect(changes.diffFull).toBe(false);
  });
});

describe("repo store listeners", () => {
  it("onOpen returns an unsubscribe", async () => {
    resetMock();
    let calls = 0;
    const off = repo.onOpen(() => calls++);
    await repo.open(MOCK_ROOT);
    off();
    await repo.open(MOCK_ROOT);
    expect(calls).toBe(1);
  });
});

describe("changes store under watcher churn", () => {
  beforeEach(async () => {
    resetMock();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("a slow status still lands while newer refreshes keep arriving", async () => {
    const { holdMock, mockClean } = await import("../mock");
    expect(changes.total).toBe(7);
    mockClean();
    const releaseFirst = holdMock("get_status");
    const first = changes.refresh();
    await tick();
    // The watcher fires again before the slow status returns.
    const releaseSecond = holdMock("get_status");
    const second = changes.refresh();
    releaseFirst();
    await first;
    expect(changes.total).toBe(0);
    releaseSecond();
    await second;
    expect(changes.total).toBe(0);
    expect(changes.loading).toBe(false);
  });

  it("keeps at most one follow-up status queued behind the running one", async () => {
    const { holdMock } = await import("../mock");
    mockCalls.length = 0;
    const release = holdMock("get_status");
    const runs = [changes.refresh(), changes.refresh(), changes.refresh(), changes.refresh()];
    await tick();
    expect(mockCalls.filter((c) => c.command === "get_status")).toHaveLength(1);
    release();
    await Promise.all(runs);
    expect(mockCalls.filter((c) => c.command === "get_status")).toHaveLength(2);
    expect(changes.view?.entries).toHaveLength(7);
  });

  it("runs stage and unstage one at a time, in the order they were asked", async () => {
    const { holdMock } = await import("../mock");
    mockCalls.length = 0;
    const release = holdMock("stage_paths");
    const ops = [
      changes.stage(["Config/DefaultEngine.ini"]),
      changes.unstage(["Content/Maps/L_HeroLevel.umap"]),
      changes.stage(["Docs/OldIntro.txt"]),
    ];
    await tick();
    const index = () => mockCalls.filter((c) => c.command === "stage_paths" || c.command === "unstage_paths");
    expect(index()).toHaveLength(1);
    expect(changes.busy).toBe(true);
    release();
    await Promise.all(ops);
    expect(index().map((c) => [c.command, c.args.paths])).toEqual([
      ["stage_paths", ["Config/DefaultEngine.ini"]],
      ["unstage_paths", ["Content/Maps/L_HeroLevel.umap"]],
      ["stage_paths", ["Docs/OldIntro.txt"]],
    ]);
    expect(changes.busy).toBe(false);
  });

  it("reloads the capped diff on every refresh (R12: cheap, never stale)", async () => {
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await vi.waitFor(() => expect(changes.diff).not.toBeNull());
    mockCalls.length = 0;
    await changes.refresh();
    await tick();
    const loads = mockCalls.filter((c) => c.command === "file_diff").map((c) => c.args.full);
    // One per status that landed (a refresh queued by the churn tests may land too).
    expect(loads.length).toBeGreaterThanOrEqual(1);
    expect(loads.every((full) => full === false)).toBe(true);
  });
});

describe("changes store toast origin (R13)", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("a failing watcher-driven status shows one toast for repeats", async () => {
    const err = { kind: "process", message: "git status failed" };
    failMock("get_status", err);
    await changes.refresh();
    failMock("get_status", err);
    await changes.refresh();
    expect(toasts.items.filter((t) => t.message === err.message)).toHaveLength(1);
  });

  it("says nothing about reads that ended because the repository was opened again", async () => {
    const err = { kind: "cancelled", message: "process was cancelled" };
    const before = changes.view;
    failMock("get_status", err);
    await changes.refresh();
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    failMock("file_diff", err);
    await changes.loadDiff(false);
    expect(toasts.items).toHaveLength(0);
    expect(changes.view).toBe(before);
    expect(changes.diffFailed).toBe(false);
  });

  it("a user action that fails again shows its toast again (bumped, not dropped)", async () => {
    const err = { kind: "busy", message: "A commit is in progress" };
    failMock("stage_paths", err);
    await changes.stage(["Config/DefaultEngine.ini"]);
    const first = toasts.items.find((t) => t.message === err.message)!.id;
    failMock("stage_paths", err);
    await changes.stage(["Config/DefaultEngine.ini"]);
    const shown = toasts.items.filter((t) => t.message === err.message);
    expect(shown).toHaveLength(1);
    expect(shown[0].id).not.toBe(first);
  });
});
