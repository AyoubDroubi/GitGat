import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, failMock, resetMock } from "../mock";
import { branches } from "./branches.svelte";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

describe("branch errors", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    await branches.refresh();
  });

  it("an unmerged delete explains itself and never suggests git branch -D", async () => {
    failMock("delete_branch", {
      kind: "not_fully_merged",
      message: "error: the branch 'main' is not fully merged. hint: run 'git branch -D main'",
    });
    expect(await branches.remove("main")).toBe(false);
    const shown = toasts.items.map((t) => t.message);
    expect(shown).toContain(
      "This branch has commits that are not merged yet, so Gate keeps it: deleting it could lose them.",
    );
    expect(shown.some((m) => m.includes("-D"))).toBe(false);
  });
});
