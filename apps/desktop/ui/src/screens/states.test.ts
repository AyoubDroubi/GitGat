// How the states of states.test.ts (stores) look on the screens.
import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Toast from "../lib/components/Toast.svelte";
import TopBar from "../lib/components/TopBar.svelte";
import { failMock, holdMock, MOCK_ROOT, mockCalls, mockClean, mockEditFile, mockGitCase, resetMock } from "../lib/mock";
import type { MockGitCase } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Branches from "./Branches.svelte";
import Changes from "./Changes.svelte";
import History from "./History.svelte";

async function openIn(which: MockGitCase | null) {
  resetMock();
  toasts.clear();
  changes.filter = "";
  mockGitCase(which);
  await repo.open(MOCK_ROOT);
  await Promise.all([changes.refresh(), repo.refreshHead(), branches.refresh()]);
}

const text = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, " ").trim();

const open = (c: HTMLElement) => c.querySelector<HTMLElement>("dialog[open]");

describe("a HEAD without a branch", () => {
  beforeEach(() => openIn("detached"));

  it("stands where the branch name goes", () => {
    const { getByTitle } = render(TopBar);
    const short = repo.summary!.detachedAt!.slice(0, 7);
    expect(text(getByTitle(/^Detached HEAD at/))).toBe(`No branch · ${short}`);
  });

  it("is said before the commit, with a way out", async () => {
    const { getByRole } = render(Changes);
    const note = getByRole("note");
    expect(text(note)).toContain("this commit will belong to no branch");
    expect(getByRole("button", { name: "Commit 2 files to no branch" })).toBeTruthy();
    await fireEvent.click(within(note).getByRole("button", { name: "Create a branch first" }));
    expect(route.current).toBe("branches");
  });

  it("is not said on a branch, nor in a new repository", async () => {
    await openIn(null);
    expect(render(Changes).queryByRole("note")).toBeNull();
    await openIn("new");
    const { container } = render(TopBar);
    expect(text(container.querySelector(".branch"))).toBe("main");
  });
});

describe("switching away from commits without a branch", () => {
  it("explains it and creates a branch at the commit", async () => {
    await openIn("detached-commits");
    const { container, getByRole, getByLabelText, queryByRole } = render(Branches);
    const main = await waitFor(() => container.querySelector<HTMLElement>('[data-branch="main"]')!);
    await fireEvent.click(within(main).getByRole("button", { name: "Switch" }));
    const alert = await waitFor(() => getByRole("alert"));
    expect(text(alert)).toContain("Can't switch to main yet");
    expect(text(alert)).toContain("switching away would lose them");
    await fireEvent.click(within(alert).getByRole("button", { name: "Create a branch here" }));
    expect(text(container.querySelector("#new-branch"))).toContain("The commit you are on");
    await fireEvent.input(getByLabelText("Branch name"), { target: { value: "cave" } });
    await fireEvent.submit(container.querySelector("#new-branch form")!);
    await waitFor(() => expect(queryByRole("alert")).toBeNull());
    await waitFor(() => expect(branches.local.some((b) => b.name === "cave")).toBe(true));
  });
});

describe("files with conflicts", () => {
  it("are counted beside Stage all, which leaves them", async () => {
    await openIn("conflicts");
    const { getByRole, container } = render(Changes);
    const header = [...container.querySelectorAll('[data-row="header"]')].at(-1);
    expect(text(header)).toContain("Changes · 7 · 2 with conflicts");
    await fireEvent.click(getByRole("button", { name: "Stage all" }));
    // The third is locked by a teammate, which Stage all never takes either.
    await waitFor(() => expect(changes.unstaged).toHaveLength(3));
    expect(changes.unstaged.filter((e) => !e.conflicted).map((e) => e.lockOwner?.name)).toEqual(["Sara Haddad"]);
  });
});

describe("files left by a switch or pull that did not finish", () => {
  const row = (c: HTMLElement, key: string) => c.querySelector<HTMLElement>(`[data-key="${key}"]`);
  const input = (c: HTMLElement) => c.querySelector<HTMLInputElement>('form[aria-label="Commit"] input')!;

  it("says what stopped, how many files and what to do, and marks them", async () => {
    await openIn("switch-stopped");
    const { container, getByRole } = render(Changes);
    const notice = text(getByRole("status", { name: "Unfinished switch" }))!;
    expect(notice).toContain("A switch did not finish: 5 files are not in place");
    expect(notice).toContain("Restore 2 left-over files.");
    expect(notice).toContain("Delete 1 new left-over file in the folder yourself.");
    expect(notice).toContain("Unstage 1 file first: M_Sand.uasset.");
    expect(notice).toContain("1 file may hold somebody's own work: look at it");
    expect(text(row(container, "unstaged:Content/Materials/M_Water.uasset"))).toContain("Left over");
    expect(text(row(container, "unstaged:Content/Audio/A_River.uasset"))).toContain("Check first");
    expect(text(row(container, "unstaged:Config/DefaultEngine.ini"))).not.toMatch(/Left over|Check first/);
  });

  it("restores only files whose content git has, after asking", async () => {
    await openIn("switch-stopped");
    const { container, getByRole } = render(Changes);
    await fireEvent.click(getByRole("button", { name: "Restore 2 files…" }));
    const dialog = open(container)!;
    expect(text(dialog)).toContain("Restore 2 left-over files?");
    expect(text(dialog)).not.toContain("A_River");
    mockCalls.length = 0;
    await fireEvent.click(within(dialog).getByRole("button", { name: "Restore 2 files" }));
    await waitFor(() => expect(changes.leftOver.size).toBe(3));
    expect(mockCalls.find((c) => c.command === "restore_left_over")).toMatchObject({
      args: { paths: ["Content/Materials/M_Water.uasset", "Content/Blueprints/BP_Bridge.uasset"] },
    });
  });

  it("a commit with one needs a second, deliberate step", async () => {
    await openIn("switch-stopped");
    const { container, getByRole } = render(Changes);
    expect(text(getByRole("note", { name: "Left-over files staged" }))).toContain("1 staged file is left over from a switch");
    const commits = () => mockCalls.filter((c) => c.command === "commit").map((c) => c.args.withLeftOver);
    const commit = async () => {
      await fireEvent.input(input(container), { target: { value: "Water" } });
      await fireEvent.submit(getByRole("form", { name: "Commit" }));
      await waitFor(() => expect(open(container)).not.toBeNull());
      return open(container)!;
    };
    mockCalls.length = 0;
    const first = await commit();
    expect(text(first)).toContain("Commit 1 left-over file?");
    expect(text(first)).toContain("M_Sand.uasset");
    await fireEvent.click(within(first).getByRole("button", { name: "Go back" }));
    await waitFor(() => expect(changes.committing).toBe(false));
    expect(commits()).toEqual([false]);
    expect(input(container).value).toBe("Water");
    expect(changes.stagedLeftOver).toBe(1);

    const second = await commit();
    await fireEvent.click(within(second).getByRole("button", { name: "Commit anyway" }));
    await waitFor(() => expect(changes.stagedTotal).toBe(0));
    expect(commits()).toEqual([false, false, true]);
    await waitFor(() => expect(input(container).value).toBe(""));
  });

  it("says that nothing was committed when another screen is shown by then", async () => {
    await openIn("switch-stopped");
    const { container, getByRole, unmount } = render(Changes);
    const release = holdMock("commit");
    await fireEvent.input(input(container), { target: { value: "Water" } });
    await fireEvent.submit(getByRole("form", { name: "Commit" }));
    await waitFor(() => expect(changes.committing).toBe(true));
    unmount();
    release();
    await waitFor(() => expect(changes.committing).toBe(false));
    expect(toasts.items.map((t) => t.message)).toEqual([
      "Nothing was committed: some staged files are left over. Commit on Changes to look at them.",
    ]);
    expect(changes.stagedLeftOver).toBe(1);
  });

  it("Stage all leaves them out and says so", async () => {
    await openIn("switch-stopped");
    await changes.stageAll(changes.unstaged);
    expect(changes.unstaged.map((e) => e.path).filter((p) => changes.leftOver.has(p))).toHaveLength(4);
    expect(changes.stagedLeftOver).toBe(1);
    expect(toasts.items.map((t) => t.message)).toEqual([
      "Left out 4 files left over by a switch or pull. Put them in order first.",
    ]);
  });

  it("discarding one of unknown content warns first", async () => {
    await openIn("switch-stopped");
    const { container, getByRole } = render(Changes);
    changes.select({ path: "Content/Audio/A_River.uasset", side: "unstaged" });
    await waitFor(() => expect(getByRole("button", { name: "Discard…" })).toBeTruthy());
    await fireEvent.click(getByRole("button", { name: "Discard…" }));
    expect(text(open(container))).toContain("may hold somebody's own work");
  });

  it("an edited one is the person's own again, and nothing is said in order", async () => {
    await openIn("switch-stopped");
    mockEditFile("Content/Audio/A_River.uasset");
    await changes.refresh();
    expect(changes.leftOver.has("Content/Audio/A_River.uasset")).toBe(false);
    await openIn(null);
    expect(render(Changes).queryByRole("status", { name: /Unfinished/ })).toBeNull();
  });

  it("a switch blocked by one of unknown content does not advise to commit or discard it", async () => {
    await openIn("switch-stopped");
    for (const f of changes.leftOver.values()) if (f.state !== "unknown") mockEditFile(f.path);
    const { container, getByRole } = render(Branches);
    const main = await waitFor(() => container.querySelector<HTMLElement>('[data-branch="main"]')!);
    await fireEvent.click(within(main).getByRole("button", { name: "Switch" }));
    const alert = await waitFor(() => getByRole("alert"));
    await waitFor(() => expect(text(alert)).toContain("may hold somebody's own work"));
    expect(text(alert)).not.toContain("Commit them or discard");
  });

  it("says so when they cannot be told", async () => {
    await openIn("unfinished-unknown");
    const { getByRole } = render(Changes);
    expect(text(getByRole("status", { name: "Unfinished operation" }))).toContain("Look at each file before you commit it");
    expect(changes.total).toBeGreaterThan(0);
  });
});

describe("a killed switch that left index.lock", () => {
  it("is named, with and without files", async () => {
    await openIn("switch-stopped");
    const left = changes.view!.unfinished!;
    const { getByRole } = render(Changes);
    const notice = () => text(getByRole("status", { name: "Unfinished switch" }))!;
    expect(notice()).not.toContain("index.lock");
    changes.view = { ...changes.view!, unfinished: { ...left, indexLockLeft: true } };
    await waitFor(() => expect(notice()).toContain("It left the file index.lock"));
    expect(notice()).toContain("files are not in place");
    changes.view = { ...changes.view!, unfinished: { ...left, files: [], indexLockLeft: true } };
    await waitFor(() => expect(notice()).not.toContain("in place"));
    expect(notice()).toContain("If no other git program is running, delete it.");
  });
});

describe("one file left by a switch", () => {
  it("is spoken of as one, in the notice and the dialog", async () => {
    await openIn("switch-stopped");
    const only = changes.view!.unfinished!.files.filter((f) => f.path.endsWith("M_Water.uasset"));
    changes.view = { ...changes.view!, unfinished: { operation: "switch", files: only } };
    const { container, getByRole } = render(Changes);
    const notice = text(getByRole("status", { name: "Unfinished switch" }))!;
    expect(notice).toContain("1 file is not in place It is marked below. Committing it would undo or repeat");
    expect(notice).toContain("If another program has it open, close it there first.");
    expect(notice).not.toMatch(/\b[Tt]hem\b|\b[Tt]hey\b/);
    await fireEvent.click(getByRole("button", { name: "Restore 1 file…" }));
    const dialog = text(open(container))!;
    expect(dialog).toContain("It holds a version that git has");
    expect(dialog).not.toMatch(/\b[Tt]hem\b|\b[Tt]hey\b/);
  });
});

describe("the toast about files a switch left", () => {
  const LONG_AFTER = 60_000;

  async function failedSwitch() {
    await openIn("switch-in-use");
    vi.useFakeTimers({ shouldAdvanceTime: true });
    await branches.switchTo("main");
    expect(toasts.items).toHaveLength(1);
  }
  afterEach(() => vi.useRealTimers());

  it("goes once the files are in order, on any screen", async () => {
    await failedSwitch();
    await vi.advanceTimersByTimeAsync(LONG_AFTER);
    await changes.refresh();
    expect(toasts.items).toHaveLength(1);
    mockClean();
    await changes.refresh();
    expect(toasts.items).toHaveLength(0);
  });

  it("goes when the person comes to the notice in Changes", async () => {
    await failedSwitch();
    render(Changes);
    await waitFor(() => expect(toasts.items).toHaveLength(0));
  });

  it("stays its usual time when the notice appears beside it", async () => {
    await openIn("switch-in-use");
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { getByRole } = render(Changes);
    await branches.switchTo("main");
    await waitFor(() => expect(getByRole("status", { name: "Unfinished switch" })).toBeTruthy());
    expect(toasts.items).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(9_000);
    expect(toasts.items).toHaveLength(0);
  });

  it("stays when no status ever lists the files: it is the only word of the failure", async () => {
    await openIn("switch-in-use");
    vi.useFakeTimers({ shouldAdvanceTime: true });
    toasts.error({ kind: "partly_updated", message: "x", files: [{ path: "a", state: "previous", isNew: false }] });
    await changes.refresh();
    expect(toasts.items).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(LONG_AFTER);
    expect(toasts.items).toHaveLength(1);
  });

  it("goes when another repository opens", async () => {
    await failedSwitch();
    changes.reset();
    expect(toasts.items).toHaveLength(0);
  });
});

describe("long errors", () => {
  it("show file names as a short list and stay until dismissed", async () => {
    await openIn("switch-in-use");
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { container, getByRole } = render(Toast);
      await branches.switchTo("main");
      await vi.advanceTimersByTimeAsync(60_000);
      const items = [...container.querySelectorAll("li")];
      expect(items).toHaveLength(4);
      expect(text(items[0])).toMatch(/MI_CanyonRock_Weathered_01\.uasset$/);
      expect(text(items[3])).toBe("and 11 more");
      expect(text(container)).toContain("Close that program, then restore the 14 files in Changes.");
      expect(container.textContent).not.toContain("`");
      await fireEvent.click(getByRole("button", { name: "Close" }));
      expect(toasts.items).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("a diff that could not be read", () => {
  const FAILED = "The changes of this file could not be read.";

  it("is said in Changes, with a way to try again", async () => {
    await openIn(null);
    const { container, getByRole, queryByText, findByText } = render(Changes);
    // Opening the screen reads the status and the diff again: let that end first.
    await changes.refresh();
    await new Promise((r) => setTimeout(r, 0));
    const other = changes.rows().find((r) => r.path !== changes.selected?.path)!;
    failMock("file_diff", { kind: "io", message: "The file is in use." });
    changes.select(other);
    await findByText(FAILED);
    expect(queryByText("Select a file to see its changes.")).toBeNull();
    await fireEvent.click(getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(changes.diff).not.toBeNull());
    expect(container.textContent).not.toContain(FAILED);
  });

  it("is said for the file of a commit too", async () => {
    await openIn(null);
    const { container, getByRole, findByText } = render(History);
    await history.refresh();
    history.select(0);
    await waitFor(() => expect(history.files?.files.length).toBeGreaterThan(0));
    failMock("commit_file_diff", { kind: "io", message: "Broken" });
    await history.selectFile(history.files!.files[0].path);
    await findByText(FAILED);
    await fireEvent.click(getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(history.fileDiff).not.toBeNull());
    expect(container.textContent).not.toContain(FAILED);
  });
});
