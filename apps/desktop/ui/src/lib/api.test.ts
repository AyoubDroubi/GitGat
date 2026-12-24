import { beforeEach, describe, expect, it } from "vitest";
import * as api from "./api";
import { ApiError, toApiError } from "./api";
import { MOCK_ROOT, resetMock } from "./mock";

async function open(path: string) {
  const summary = await api.openRepo(path);
  api.useRepo(summary);
  return summary;
}

describe("toApiError", () => {
  it("keeps kind and message of a backend error object", () => {
    const e = toApiError({ kind: "dirty_worktree", message: "commit or discard first" });
    expect(e).toBeInstanceOf(ApiError);
    expect(e.kind).toBe("dirty_worktree");
    expect(e.message).toBe("commit or discard first");
  });

  it("maps a plain string rejection (Tauri arg errors) to internal", () => {
    const e = toApiError("invalid args `paths` for command `stage_paths`");
    expect(e.kind).toBe("internal");
    expect(e.message).toBe("invalid args `paths` for command `stage_paths`");
  });

  it("maps anything else to internal", () => {
    expect(toApiError(undefined).kind).toBe("internal");
    expect(toApiError({ kind: 3 }).kind).toBe("internal");
    expect(toApiError(new Error("boom")).message).toContain("boom");
  });
});

describe("api over the mock backend", () => {
  beforeEach(() => {
    resetMock();
    api.useRepo(null);
  });

  it("uses the mock outside Tauri", () => {
    expect(api.isMock()).toBe(true);
  });

  it("opens the fixture repository", async () => {
    const s = await open(MOCK_ROOT);
    expect(s.name).toBe("ShafaqGame");
    expect(s.branch).toBe("feature/hero-level");
  });

  it("serves the 7 fixture changes", async () => {
    await open(MOCK_ROOT);
    const v = await api.getStatus();
    expect(v.entries).toHaveLength(7);
    expect(v.entries.map((e) => e.path)).toContain("Docs/Levels/مستوى_الكهف.md");
    expect(v.lockability.state).toBe("ok");
  });

  it("rejects with ApiError when no repository is open", async () => {
    await expect(api.getStatus()).rejects.toMatchObject({ kind: "no_repository" });
    await expect(api.getStatus()).rejects.toBeInstanceOf(ApiError);
  });

  it("stage and unstage mutate the in-memory state", async () => {
    await open(MOCK_ROOT);
    await api.stagePaths(["Config/DefaultEngine.ini"]);
    let e = (await api.getStatus()).entries.find((x) => x.path === "Config/DefaultEngine.ini");
    expect(e?.staged).toBe("M");
    expect(e?.unstaged).toBeNull();
    await api.unstagePaths(["Config/DefaultEngine.ini"]);
    e = (await api.getStatus()).entries.find((x) => x.path === "Config/DefaultEngine.ini");
    expect(e?.staged).toBeNull();
    expect(e?.unstaged).toBe("M");
  });

  it("discard refuses untracked files", async () => {
    await open(MOCK_ROOT);
    await expect(api.discardPaths(["Docs/Levels/مستوى_الكهف.md"])).rejects.toMatchObject({
      kind: "untracked_discard",
    });
  });

  it("commit removes the staged changes and returns an id", async () => {
    await open(MOCK_ROOT);
    const id = await api.commit("feat(level): hero door");
    expect(id).toMatch(/^[0-9a-f]{40}$/);
    const v = await api.getStatus();
    expect(v.entries.filter((e) => e.staged)).toHaveLength(0);
    expect(v.entries).toHaveLength(5);
  });

  it("commit with a blank message is invalid_input", async () => {
    await open(MOCK_ROOT);
    await expect(api.commit("  ")).rejects.toMatchObject({ kind: "invalid_input" });
  });

  it("diffs a text file and a binary LFS file", async () => {
    await open(MOCK_ROOT);
    const ini = await api.fileDiff("Config/DefaultEngine.ini", false);
    expect(ini.kind.type).toBe("text");
    const umap = await api.fileDiff("Content/Maps/L_HeroLevel.umap", true);
    expect(umap.kind).toMatchObject({ type: "binary", isLfs: true });
  });

  it("each open bumps the status generation", async () => {
    await open(MOCK_ROOT);
    const g1 = (await api.getStatus()).generation;
    await open(MOCK_ROOT);
    const g2 = (await api.getStatus()).generation;
    expect(g2).toBeGreaterThan(g1);
  });

  it("recents include a missing folder", async () => {
    const r = await api.recentRepos();
    expect(r.some((x) => !x.exists)).toBe(true);
  });
});
