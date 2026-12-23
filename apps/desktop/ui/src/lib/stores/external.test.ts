import { beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_ROOT, mockCalls, mockEmitRepoChanged, mockOutsideSwitch, resetMock } from "../mock";
import { branches } from "./branches.svelte";
import { changes } from "./changes.svelte";
import { repo } from "./repo.svelte";
import { watchExternalChanges } from "./sync.svelte";

describe("changes made outside the app", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("a repo-changed after a terminal switch moves the head branch and the branch list", async () => {
    await changes.startWatching();
    const off = watchExternalChanges();
    await branches.refresh();
    expect(repo.summary?.branch).toBe("feature/hero-level");
    mockOutsideSwitch("main");
    mockCalls.length = 0;
    mockEmitRepoChanged();
    await vi.waitFor(() => expect(repo.summary?.branch).toBe("main"), { timeout: 2000 });
    await vi.waitFor(() => expect(branches.local.find((b) => b.isHead)?.name).toBe("main"));
    expect(mockCalls.some((c) => c.command === "get_status")).toBe(true);
    off();
  });
});
