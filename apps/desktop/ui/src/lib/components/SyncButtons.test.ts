import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, answerMock, failMock, holdMock, mockCalls, resetMock } from "../mock";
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

  it("says how far a push is, step by step, and nothing of it afterwards", async () => {
    const release = holdMock("push");
    const { getByRole, findByRole } = render(SyncButtons);
    answerMock("network_progress")({ step: "preparing", percent: null, done: 5, total: null, bytes: null });
    await fireEvent.click(getByRole("button", { name: "Push 2" }));
    expect(getByRole("button", { name: "Pushing…" })).toBeTruthy();
    await findByRole("button", { name: "Preparing…" });
    answerMock("network_progress")({ step: "sendingAssets", percent: 45, done: 1, total: 2, bytes: 12 * 1024 * 1024 });
    await findByRole("button", { name: "Sending large files 45% · 12.0 MB" });
    failMock("network_progress", { kind: "internal", message: "gone" });
    await findByRole("button", { name: "Pushing…" });
    release();
    await findByRole("button", { name: "Push" });
    expect(sync.progress).toBeNull();
    const asked = () => mockCalls.filter((c) => c.command === "network_progress").length;
    const before = asked();
    await new Promise((done) => setTimeout(done, 700));
    expect(asked()).toBe(before);
  });

  it("does not call a size a limit when some of it is not known", async () => {
    const { getByRole } = render(SyncButtons);
    answerMock("push_size")({ commits: 2, files: 3, bytes: 2048, unmeasured: 1 });
    const push = getByRole("button", { name: "Push 2" });
    await fireEvent.pointerEnter(push);
    await waitFor(() => expect(push.title).toBe("Sends 2 commits with 3 files, 2.0 KB and 1 file of unknown size"));
  });

  it("says how much a push sends once the mouse or the focus is on it", async () => {
    const { getByRole } = render(SyncButtons);
    const push = getByRole("button", { name: "Push 2" });
    const asked = () => mockCalls.filter((c) => c.command === "push_size");
    expect(asked()).toEqual([]);
    await fireEvent.pointerEnter(push);
    await waitFor(() => expect(push.title).toBe("Sends 2 commits with 14 files, up to 2.3 GB"));
    expect(asked()[0].args).toEqual({ branch: "feature/hero-level" });
    // Pull and Fetch have nothing to measure, and the answer stays while nothing changed.
    await fireEvent.pointerEnter(getByRole("button", { name: "Fetch" }));
    await fireEvent.focus(push);
    expect(asked()).toHaveLength(1);

    await sync.run("push");
    await waitFor(() => expect(getByRole("button", { name: "Push" }).title).toBe("Nothing to push"));
    await fireEvent.pointerEnter(getByRole("button", { name: "Push" }));
    expect(asked()).toHaveLength(1);
  });

  it("says nothing when the size can't be told", async () => {
    failMock("push_size", { kind: "process", message: "no" });
    const { getByRole } = render(SyncButtons);
    const push = getByRole("button", { name: "Push 2" });
    await fireEvent.focus(push);
    await waitFor(() => expect(mockCalls.some((c) => c.command === "push_size")).toBe(true));
    await new Promise((r) => setTimeout(r, 0));
    expect(push.title).toBe("");
    expect(toasts.items).toEqual([]);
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

  it("can pull into a branch that has no commits yet", () => {
    repo.head = null;
    repo.summary = { ...repo.summary!, branch: "main", detachedAt: null };
    const { getByRole } = render(SyncButtons);
    expect((getByRole("button", { name: "Pull" }) as HTMLButtonElement).disabled).toBe(false);
    expect((getByRole("button", { name: "Push" }) as HTMLButtonElement).disabled).toBe(true);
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
      expect(toasts.items.map((t) => t.message)).toContain("The server has new commits. Pull first, then push again."),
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

describe("SyncButtons without an upstream", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("disables Pull with a reason when the branch has no upstream", async () => {
    repo.head = { ...repo.head!, upstream: null };
    const { getByRole } = render(SyncButtons);
    const pull = getByRole("button", { name: "Pull" }) as HTMLButtonElement;
    expect(pull.disabled).toBe(true);
    expect(pull.title).toContain("no upstream");
  });

  it("disables Pull when the upstream is gone", async () => {
    repo.head = { ...repo.head!, gone: true };
    const { getByRole } = render(SyncButtons);
    expect((getByRole("button", { name: "Pull" }) as HTMLButtonElement).title).toContain("gone");
  });

  it("a stopped fetch refreshes: some branches may have come", async () => {
    failMock("fetch", { kind: "cancelled", message: "cancelled" });
    mockCalls.length = 0;
    await sync.run("fetch");
    await waitFor(() => expect(mockCalls.map((c) => c.command)).toContain("get_status"));
  });

  it("a stopped push is not called undone: the server may have it", async () => {
    failMock("push", { kind: "cancelled", message: "cancelled" });
    toasts.clear();
    await sync.run("push");
    expect(toasts.items.map((t) => t.message)).toContain("Push stopped. The server may have it already: fetch to see.");
  });

  it("a failed fetch refreshes too: other branches may have moved before the one that failed", async () => {
    failMock("fetch", { kind: "process", message: "could not resolve host" });
    mockCalls.length = 0;
    await sync.run("fetch");
    await waitFor(() => expect(mockCalls.map((c) => c.command)).toContain("get_status"));
  });
});

describe("SyncButtons messages and worktree operations", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("a diverged pull names a safe way on, never git's own hint to rebase", async () => {
    failMock("pull", {
      kind: "diverged",
      message: "hint: git rebase … fatal: Not possible to fast-forward, aborting.",
    });
    failMock("combine_preview", { kind: "gix", message: "object not found" });
    const { getByRole } = render(SyncButtons);
    await fireEvent.click(getByRole("button", { name: "Pull" }));
    await waitFor(() =>
      expect(toasts.items.map((t) => t.message)).toContain(
        "You and the server both have new commits, and Gate could not look at how to join them. Run `git pull --no-rebase` in a terminal, in this folder.",
      ),
    );
    expect(toasts.items.some((t) => /hint:|git rebase/.test(t.message))).toBe(false);
  });

  it("busy from the worktree slot says a branch switch is in progress", async () => {
    failMock("pull", { kind: "busy", message: "A branch switch is in progress" });
    const { getByRole } = render(SyncButtons);
    await fireEvent.click(getByRole("button", { name: "Pull" }));
    await waitFor(() => expect(toasts.items.map((t) => t.message)).toContain("A branch switch is in progress"));
  });

  it("disables every sync button while a branch switch runs", async () => {
    const { branches } = await import("../stores/branches.svelte");
    const release = holdMock("switch_branch");
    const { getByRole } = render(SyncButtons);
    const switching = branches.switchTo("main");
    await waitFor(() => expect((getByRole("button", { name: "Fetch" }) as HTMLButtonElement).disabled).toBe(true));
    expect((getByRole("button", { name: "Pull" }) as HTMLButtonElement).disabled).toBe(true);
    expect((getByRole("button", { name: /^Push/ }) as HTMLButtonElement).disabled).toBe(true);
    release();
    await switching;
    await waitFor(() => expect((getByRole("button", { name: "Fetch" }) as HTMLButtonElement).disabled).toBe(false));
  });
});

describe("SyncButtons say why they are off", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  const button = (r: { container: HTMLElement }, name: string | RegExp) =>
    within(r.container).getByRole("button", { name }) as HTMLButtonElement;

  it("without a remote it says so, and can still be tried after one was added in a terminal", () => {
    repo.summary = { ...repo.summary!, remote: null };
    const r = render(SyncButtons);
    for (const name of ["Fetch", "Pull", /^Push/]) {
      expect(button(r, name).disabled).toBe(false);
      expect(button(r, name).title).toBe("This repository had no remote named origin when it was opened");
    }
  });

  it("a branch that follows another one can be pushed under its own name", () => {
    repo.head = { ...repo.head!, ahead: 0, upstream: "origin/main" };
    expect(button(render(SyncButtons), "Push").disabled).toBe(false);
  });

  it("there is nothing to push when the remote has every commit", () => {
    repo.head = { ...repo.head!, ahead: 0 };
    const r = render(SyncButtons);
    expect(button(r, "Push").disabled).toBe(true);
    expect(button(r, "Push").title).toBe("Nothing to push");
  });

  it("a branch that is not published can be, also without new commits", () => {
    repo.head = { ...repo.head!, ahead: 0, upstream: null };
    expect(button(render(SyncButtons), "Publish branch").disabled).toBe(false);
  });

  it("without a branch there is nothing to push", () => {
    repo.head = null;
    repo.summary = { ...repo.summary!, branch: null, detachedAt: "a4c6200" };
    expect(button(render(SyncButtons), "Push").title).toBe("No branch is checked out: switch to one to push");
  });

  it("the others wait for the one that runs", async () => {
    const release = holdMock("fetch");
    const r = render(SyncButtons);
    await fireEvent.click(button(r, "Fetch"));
    await waitFor(() => expect(button(r, "Pull").title).toBe("Wait until the fetch is done"));
    expect(button(r, /^Push/).title).toBe("Wait until the fetch is done");
    release();
    await waitFor(() => expect(button(r, "Pull").title).toBe(""));
  });
});
