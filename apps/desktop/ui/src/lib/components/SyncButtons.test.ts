import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, failMock, holdMock, mockCalls, resetMock } from "../mock";
import { repo } from "../stores/repo.svelte";
import { sync } from "../stores/sync.svelte";
import { toasts } from "../stores/toast.svelte";
import SyncButtons from "./SyncButtons.svelte";

describe("SyncButtons", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("shows Fetch, Pull and Push with the ahead count", () => {
    const { getByRole } = render(SyncButtons);
    expect(getByRole("button", { name: "Fetch" })).toBeTruthy();
    expect(getByRole("button", { name: "Pull" })).toBeTruthy();
    expect(getByRole("button", { name: "Push 2" })).toBeTruthy();
  });

  it("disables Push (and the others) while a push is pending, with a spinner and Cancel", async () => {
    const release = holdMock("push");
    const { getByRole, queryByRole, container } = render(SyncButtons);
    const push = getByRole("button", { name: "Push 2" });
    await fireEvent.click(push);
    await waitFor(() => expect(getByRole("button", { name: "Pushing…" })).toBeTruthy());
    const pending = getByRole("button", { name: "Pushing…" }) as HTMLButtonElement;
    expect(pending.disabled).toBe(true);
    expect(pending.getAttribute("aria-busy")).toBe("true");
    expect(container.querySelector(".spinner")).not.toBeNull();
    expect((getByRole("button", { name: "Fetch" }) as HTMLButtonElement).disabled).toBe(true);
    expect((getByRole("button", { name: "Pull" }) as HTMLButtonElement).disabled).toBe(true);

    // A second start does not run a second push.
    await waitFor(() => expect(mockCalls.filter((c) => c.command === "push")).toHaveLength(1));
    expect(await sync.run("push")).toBe(false);
    expect(mockCalls.filter((c) => c.command === "push")).toHaveLength(1);

    await fireEvent.click(getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(mockCalls.some((c) => c.command === "cancel_network")).toBe(true));

    release();
    await waitFor(() => expect(queryByRole("button", { name: "Cancel" })).toBeNull());
    await waitFor(() => expect(getByRole("button", { name: "Push" })).toBeTruthy());
    expect(mockCalls.filter((c) => c.command === "push")[0].args).toEqual({
      branch: "feature/hero-level",
      setUpstream: false,
    });
  });

  it("refreshes status, branches and history after a sync", async () => {
    render(SyncButtons);
    mockCalls.length = 0;
    await sync.run("fetch");
    const commands = mockCalls.map((c) => c.command);
    expect(commands).toContain("fetch");
    expect(commands).toContain("get_status");
    expect(commands).toContain("list_branches");
    expect(commands).toContain("history_page");
  });

  it("busy shows 'Another sync is running'", async () => {
    failMock("fetch", { kind: "busy", message: "network is already in progress" });
    const { getByRole } = render(SyncButtons);
    await fireEvent.click(getByRole("button", { name: "Fetch" }));
    await waitFor(() => expect(toasts.items.map((t) => t.message)).toContain("Another sync is running"));
  });

  it("a rejected push says to pull first", async () => {
    failMock("push", { kind: "rejected_non_fast_forward", message: "rejected" });
    const { getByRole } = render(SyncButtons);
    await fireEvent.click(getByRole("button", { name: "Push 2" }));
    await waitFor(() =>
      expect(toasts.items.map((t) => t.message)).toContain("Remote has new commits — pull first"),
    );
  });

  it("a cancelled sync is a quiet info toast", async () => {
    failMock("pull", { kind: "interrupted", message: "pull was cancelled" });
    const { getByRole } = render(SyncButtons);
    await fireEvent.click(getByRole("button", { name: "Pull" }));
    await waitFor(() => expect(toasts.items.length).toBeGreaterThan(0));
    expect(toasts.items.every((t) => t.tone === "info")).toBe(true);
  });
});
