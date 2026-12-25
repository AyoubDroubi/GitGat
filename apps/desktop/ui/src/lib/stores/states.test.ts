// Operations that fail but changed something, and a HEAD without a branch.
import { describe, expect, it } from "vitest";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, holdMock, mockCalls, mockClean, mockGitCase, resetMock } from "../mock";
import type { MockGitCase } from "../mock";
import { assets } from "./assets.svelte";
import { branches } from "./branches.svelte";
import { changes } from "./changes.svelte";
import { history } from "./history.svelte";
import { repo } from "./repo.svelte";
import { sync } from "./sync.svelte";
import { toasts } from "./toast.svelte";

async function openIn(which: MockGitCase | null) {
  resetMock();
  toasts.clear();
  changes.filter = "";
  mockGitCase(which);
  await repo.open(MOCK_ROOT);
  await Promise.all([changes.refresh(), repo.refreshHead(), branches.refresh(), history.refresh()]);
  mockCalls.length = 0;
}

const called = () => new Set(mockCalls.map((c) => c.command));
const messages = () => toasts.items.map((t) => t.message);

describe("files in use", () => {
  it("a switch that failed still shows the new branch, its files and its history", async () => {
    await openIn("switch-in-use");
    expect(await branches.switchTo("main")).toBe(false);
    expect(repo.summary?.branch).toBe("main");
    expect(repo.head?.name).toBe("main");
    expect(branches.local.find((b) => b.isHead)?.name).toBe("main");
    expect(changes.total).toBe(14);
    expect(called()).toContain("history_page");
    expect(branches.blocked).toBeNull();
    expect(messages()[0]).toContain("`main` is checked out now");
    expect(messages()[0]).toContain("and 11 more. Close that program, then restore the 14 files in Changes.");
    // The list of assets joins the new local changes.
    await assets.load();
    expect(assets.head?.facets?.changed).toBe(14);
  });

  it("a pull that stopped half way shows what it left, and the next one explains it", async () => {
    await openIn("pull-in-use");
    expect(await sync.run("pull")).toBe(false);
    expect(changes.total).toBe(4);
    expect(repo.head?.behind).toBe(3);
    expect([...called()]).toEqual(expect.arrayContaining(["get_status", "list_branches", "head", "history_page"]));
    expect(await sync.run("pull")).toBe(false);
    expect(messages().at(-1)).toMatch(
      /^Files left by an earlier attempt are in the way of the pull\. Not in place: .* and 1 more\. Put the 4 files in order in Changes\.$/,
    );
    // The advice followed: nothing is left, and the pull goes through.
    mockClean();
    expect(await sync.run("pull")).toBe(true);
    expect(repo.head?.behind).toBe(0);
  });
});

describe("Stage all with conflicts", () => {
  it("sends no conflicted file and says how many it left out", async () => {
    await openIn("conflicts");
    await changes.stageAll(changes.unstaged);
    const sent = mockCalls.find((c) => c.command === "stage_all")!.args.paths as string[];
    expect(sent).toHaveLength(5);
    expect(sent).not.toContain("Config/DefaultGame.ini");
    expect(changes.unstaged.map((e) => e.path)).toEqual(["Config/DefaultGame.ini", "Content/Maps/L_Forest.umap"]);
    expect(messages()).toEqual(["Left out 2 files with conflicts. Resolve them, then mark each as resolved."]);
  });

  it("only conflicts: nothing is sent", async () => {
    await openIn("conflicts");
    await changes.stageAll(changes.unstaged.filter((e) => e.conflicted));
    expect(called()).not.toContain("stage_all");
    expect(messages()).toHaveLength(1);
  });

  it("unstaging a file that has a conflict by now says what to do", async () => {
    await openIn("conflicts");
    await changes.unstage(["Config/DefaultGame.ini"]);
    expect(changes.conflicts).toBe(2);
    expect(messages()[0]).toMatch(/^Unstaging would end a conflict .* Resolve the conflicts in those files/);
  });

  it("counts a conflict that only the backend knows of", async () => {
    await openIn("conflicts");
    const before = changes.unstaged.map((e) => ({ ...e, conflicted: false }));
    await changes.stageAll(before);
    expect(changes.conflicts).toBe(2);
    expect(messages()[0]).toMatch(/^Left out 2 files/);
  });

  it("one conflicted file named on purpose is staged", async () => {
    await openIn("conflicts");
    await changes.stage(["Config/DefaultGame.ini"]);
    expect(changes.conflicts).toBe(1);
    expect(changes.staged.map((e) => e.path)).toContain("Config/DefaultGame.ini");
  });

  it("a switch blocked by conflicts counts them", async () => {
    await openIn("conflicts");
    await branches.switchTo("main");
    expect(branches.blocked).toMatchObject({ reason: "changes", count: 8 });
  });

  it("a nested repository does not stop the rest, and says what to do when named", async () => {
    await openIn("nested");
    await changes.stageAll(changes.unstaged);
    expect(changes.unstaged.map((e) => e.path)).toEqual(["Plugins/Water"]);
    expect(messages()).toEqual(["Left out Plugins/Water: that folder is a Git repository of its own."]);
    await changes.stage(["Plugins/Water"]);
    expect(messages()[1]).toContain("Leave that folder out");
  });
});

describe("detached HEAD", () => {
  it("is known on opening, and a commit says it has no branch", async () => {
    await openIn("detached");
    expect(repo.summary).toMatchObject({ branch: null });
    const before = repo.summary!.detachedAt;
    expect(before).toMatch(/^[0-9a-f]{40}$/);
    await changes.commit("lone");
    await repo.refreshHead();
    expect(repo.summary!.detachedAt).not.toBe(before);
    expect(messages()[0]).toMatch(/^Committed [0-9a-f]{7}\. It belongs to no branch yet\.$/);
  });

  it("a branch made here ends the block on switching away", async () => {
    await openIn("detached-commits");
    expect(await branches.switchTo("main")).toBe(false);
    expect(branches.blocked).toMatchObject({ reason: "commits", target: "main" });
    expect(messages()).toEqual([]);
    expect(await branches.create("cave", undefined)).toBeNull();
    expect(branches.blocked).toBeNull();
    expect(await branches.switchTo("main")).toBe(true);
    expect(repo.summary).toMatchObject({ branch: "main", detachedAt: null });
  });

  it("pull says to switch to a branch", async () => {
    await openIn("detached");
    await sync.run("pull");
    expect(messages()[0]).toContain("Switch to a branch first");
  });

  it("a new repository has a branch", async () => {
    await openIn("new");
    expect(repo.summary).toMatchObject({ branch: "main", detachedAt: null });
    expect(repo.head).toBeNull();
  });

  it("an answer about HEAD for a repository no longer open is dropped", async () => {
    await openIn("detached");
    const release = holdMock("head");
    const refresh = repo.refreshHead();
    await repo.open(MOCK_TOOLS_ROOT);
    release();
    await refresh;
    expect(repo.summary).toMatchObject({ branch: "main", detachedAt: null });
  });
});

describe("other new kinds", () => {
  it("a name that differs in case is explained where it was typed", async () => {
    await openIn(null);
    const problem = await branches.create("MAIN", undefined);
    expect(problem).toContain("`MAIN` differs from the existing `main`");
    expect(problem).toContain("different name");
  });

  it("no upstream says to publish", async () => {
    await openIn("no-upstream");
    await sync.run("pull");
    expect(messages()[0]).toContain("Publish the branch");
  });

  it("an unsupported repository says why and leaves the open one", async () => {
    await openIn("unsupported");
    expect(await repo.open(MOCK_TOOLS_ROOT)).toBe(false);
    expect(messages()[0]).toContain("SHA-1 repositories only");
    expect(repo.summary?.root).toBe(MOCK_ROOT);
  });
});
