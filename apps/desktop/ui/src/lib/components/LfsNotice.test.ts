import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, failMock, mockCalls, mockGitCase, resetMock } from "../mock";
import { changes } from "../stores/changes.svelte";
import { repo } from "../stores/repo.svelte";
import { toasts } from "../stores/toast.svelte";
import LfsNotice from "./LfsNotice.svelte";

async function opened(which: "no-lfs" | null) {
  mockGitCase(which);
  await repo.open(MOCK_ROOT);
  await changes.refresh();
  return render(LfsNotice);
}

describe("Git LFS is not set up", () => {
  beforeEach(() => {
    resetMock();
    toasts.clear();
    mockCalls.length = 0;
  });

  it("says nothing when it is, or when no rule needs it", async () => {
    const view = await opened(null);
    expect(view.queryByRole("alert")).toBeNull();
  });

  it("says what would happen, and goes away once it is set up", async () => {
    const view = await opened("no-lfs");
    expect(view.getByRole("alert").textContent).toContain(
      "Git LFS is not set up. Large files would go into git itself, for good.",
    );
    await fireEvent.click(view.getByRole("button", { name: "Set it up" }));
    await waitFor(() => expect(view.queryByRole("alert")).toBeNull());
    expect(mockCalls.filter((c) => c.command === "set_up_lfs")).toHaveLength(1);
  });

  it("refuses to stage an asset until then", async () => {
    await opened("no-lfs");
    const asset = changes.view!.entries.find((e) => e.path.endsWith(".uasset") && e.unstaged && !e.conflicted)!;
    await changes.stage([asset.path]);
    expect(toasts.items.at(-1)?.message).toContain("Git LFS is not set up");
    expect(changes.view!.entries.find((e) => e.path === asset.path)!.unstaged).not.toBeNull();
  });

  it("stays, and says why, when it could not be set up", async () => {
    const view = await opened("no-lfs");
    failMock("set_up_lfs", { kind: "process", message: "git: 'lfs' is not a git command" });
    await fireEvent.click(view.getByRole("button", { name: "Set it up" }));
    await waitFor(() => expect(toasts.items.at(-1)?.message).toContain("not a git command"));
    expect(view.getByRole("alert")).toBeTruthy();
    expect((view.getByRole("button", { name: "Set it up" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("reads the state again also after an error: the filter may be there by then", async () => {
    const view = await opened("no-lfs");
    failMock("set_up_lfs", { kind: "process", message: "This repository has a pre-push hook of its own" });
    mockCalls.length = 0;
    await fireEvent.click(view.getByRole("button", { name: "Set it up" }));
    await waitFor(() => expect(mockCalls.some((c) => c.command === "get_status")).toBe(true));
    expect(toasts.items.at(-1)?.message).toContain("pre-push hook");
  });
});
