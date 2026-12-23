import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, failMock, mockSetRecents, resetMock } from "../mock";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

describe("reopening the last repository on launch", () => {
  beforeEach(() => {
    resetMock();
    toasts.clear();
    repo.close();
  });

  it("opens the most recent entry whose folder exists, skipping missing ones", async () => {
    mockSetRecents([
      { path: "E:\Gone", name: "Gone", lastOpened: 300, exists: false },
      { path: MOCK_TOOLS_ROOT, name: "ShafaqTools", lastOpened: 200, exists: true },
      { path: MOCK_ROOT, name: "ShafaqGame", lastOpened: 100, exists: true },
    ]);
    expect(await repo.reopenLast()).toBe(true);
    expect(repo.summary?.root).toBe(MOCK_TOOLS_ROOT);
  });

  it("stays closed and silent when that open fails", async () => {
    failMock("open_repo", { kind: "not_a_repository", message: "not a git repository" });
    expect(await repo.reopenLast()).toBe(false);
    expect(repo.summary).toBeNull();
    expect(toasts.items).toHaveLength(0);
  });

  it("stays closed when there is nothing to reopen", async () => {
    mockSetRecents([{ path: "E:\Gone", name: "Gone", lastOpened: 300, exists: false }]);
    expect(await repo.reopenLast()).toBe(false);
    expect(repo.summary).toBeNull();
  });
});
