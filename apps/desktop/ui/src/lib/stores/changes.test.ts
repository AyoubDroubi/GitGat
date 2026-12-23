import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, resetMock } from "../mock";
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
