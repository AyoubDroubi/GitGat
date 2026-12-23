import { beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_ROOT, mockCalls, resetMock } from "../mock";
import type { StatusView } from "../types";
import { changes } from "./changes.svelte";
import { repo } from "./repo.svelte";

function view(root: string, generation: number, n: number): StatusView {
  return {
    root,
    generation,
    lockability: { state: "ok" },
    entries: Array.from({ length: n }, (_, i) => ({
      path: `f${i}.txt`,
      staged: null,
      unstaged: "M",
      conflicted: false,
      renamedFrom: null,
      lockable: false,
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
