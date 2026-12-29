// What the design review of 2026-12-25 found on the screens.
import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import SyncButtons from "../lib/components/SyncButtons.svelte";
import Toast from "../lib/components/Toast.svelte";
import TopBar from "../lib/components/TopBar.svelte";
import { MOCK_ROOT, failMock, holdMock, mockCalls, mockGitCase, resetMock } from "../lib/mock";
import type { MockGitCase } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { assets } from "../lib/stores/assets.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { sync } from "../lib/stores/sync.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Assets from "./Assets.svelte";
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

const text = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, " ").trim() ?? "";
const open = (c: HTMLElement) => c.querySelector<HTMLElement>("dialog[open]");
const off = (el: HTMLElement) => (el as HTMLButtonElement).disabled;
const staged = () => mockCalls.filter((c) => c.command === "stage_paths").map((c) => c.args.paths);
const row = (c: HTMLElement, path: string) => c.querySelector<HTMLElement>(`[data-key="unstaged:${path}"]`)!;

afterEach(() => route.go("changes"));

const INI = "Config/DefaultGame.ini";
const MAP = "Content/Maps/L_Forest.umap";

describe("a file with a conflict", () => {
  beforeEach(() => openIn("conflicts"));

  it("says so in place of a diff, which git has in another form", async () => {
    mockCalls.length = 0;
    changes.select({ path: INI, side: "unstaged" });
    const { getByRole, queryByRole } = render(Changes);
    const pane = getByRole("region", { name: "Diff" });
    expect(text(pane)).toContain("This file has a conflict");
    expect(text(pane)).not.toMatch(/No line changes|Select a file/);
    await changes.refresh();
    expect(mockCalls.filter((c) => c.command === "file_diff" && c.args.path === INI)).toEqual([]);
    expect(queryByRole("button", { name: "Stage file" })).toBeNull();
    // git refuses to discard a file in this state.
    expect(off(getByRole("button", { name: "Discard…" }))).toBe(true);
  });

  it("is marked as resolved only after a question", async () => {
    changes.select({ path: INI, side: "unstaged" });
    const { container, getByRole } = render(Changes);
    mockCalls.length = 0;
    await fireEvent.click(getByRole("button", { name: "Mark as resolved…" }));
    await waitFor(() => expect(open(container)).not.toBeNull());
    expect(text(open(container))).toContain("Mark DefaultGame.ini as resolved?");
    expect(text(open(container))).toContain("<<<<<<<");
    expect(document.activeElement?.textContent?.trim()).toBe("Cancel");
    await fireEvent.click(within(open(container)!).getByRole("button", { name: "Cancel" }));
    expect(staged()).toEqual([]);
    await fireEvent.click(getByRole("button", { name: "Mark as resolved…" }));
    await waitFor(() => expect(open(container)).not.toBeNull());
    await fireEvent.click(within(open(container)!).getByRole("button", { name: "Mark as resolved" }));
    await waitFor(() => expect(staged()).toEqual([[INI]]));
  });

  it("of an Unreal asset keeps the version in the folder, and says that", async () => {
    changes.select({ path: MAP, side: "unstaged" });
    const { container, getByRole } = render(Changes);
    await fireEvent.click(getByRole("button", { name: "Mark as resolved…" }));
    await waitFor(() => expect(open(container)).not.toBeNull());
    expect(text(open(container))).toContain("The version now in the folder is the one that will be kept.");
    expect(text(open(container))).not.toContain("<<<<<<<");
  });

  it("that is gone from the folder would be deleted, and says that", async () => {
    changes.view!.entries.find((e) => e.path === MAP)!.worktreeStamp = null;
    changes.select({ path: MAP, side: "unstaged" });
    const { container, getByRole } = render(Changes);
    await fireEvent.click(getByRole("button", { name: "Mark as resolved…" }));
    await waitFor(() => expect(open(container)).not.toBeNull());
    expect(text(open(container))).toContain("It is not in the folder: marking it as resolved deletes it.");
  });

  it("asks from the keyboard and the checkbox too", async () => {
    const { container, getByRole } = render(Changes);
    mockCalls.length = 0;
    await fireEvent.click(within(row(container, INI)).getByRole("checkbox", { name: "Mark DefaultGame.ini as resolved" }));
    await waitFor(() => expect(open(container)).not.toBeNull());
    await fireEvent.click(within(open(container)!).getByRole("button", { name: "Cancel" }));
    const button = within(row(container, INI)).getByRole("button");
    await fireEvent.keyDown(button, { key: " " });
    await waitFor(() => expect(open(container)).not.toBeNull());
    expect(staged()).toEqual([]);
    expect(getByRole("button", { name: "Stage all" })).toBeTruthy();
  });

  it("is not marked once it was resolved elsewhere while the question was open", async () => {
    changes.select({ path: INI, side: "unstaged" });
    const { container, getByRole } = render(Changes);
    await fireEvent.click(getByRole("button", { name: "Mark as resolved…" }));
    await waitFor(() => expect(open(container)).not.toBeNull());
    await repo.open(MOCK_ROOT);
    await waitFor(() => expect(open(container)).toBeNull());
    expect(staged()).toEqual([]);
  });
});

describe("index.lock left behind", () => {
  async function locked() {
    await openIn("switch-stopped");
    changes.view = { ...changes.view!, unfinished: { ...changes.view!.unfinished!, indexLockLeft: true } };
  }

  it("closes what git would refuse, and leaves Fetch and Push", async () => {
    await locked();
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    const { container, getByRole } = render(Changes);
    for (const name of ["Stage file", "Discard…", "Stage all", "Unstage all", "Restore 2 files…", "Pull"]) {
      expect(off(getByRole("button", { name })), name).toBe(true);
    }
    for (const name of ["Stage file", "Stage all"]) expect(getByRole("button", { name }).title).toContain("index.lock");
    for (const name of ["Fetch", "Push 2"]) expect(off(getByRole("button", { name })), name).toBe(false);
    await fireEvent.input(container.querySelector('form[aria-label="Commit"] input')!, { target: { value: "x" } });
    expect(off(getByRole("button", { name: /^Commit 3 files/ }))).toBe(true);
    mockCalls.length = 0;
    await fireEvent.submit(getByRole("form", { name: "Commit" }));
    await fireEvent.keyDown(within(row(container, "Config/DefaultEngine.ini")).getByRole("button"), { key: " " });
    expect(mockCalls.filter((c) => /commit$|stage/.test(c.command))).toEqual([]);
    expect(getByRole("button", { name: "Pull" }).title).toContain("index.lock");
  });

  it("closes Switch in Branches", async () => {
    await locked();
    const { container } = render(Branches);
    const main = await waitFor(() => container.querySelector<HTMLElement>('[data-branch="main"]')!);
    expect(off(within(main).getByRole("button", { name: "Switch" }))).toBe(true);
    mockCalls.length = 0;
    await fireEvent.keyDown(main.querySelector("[data-row-button]")!, { key: "Enter" });
    expect(mockCalls.filter((c) => c.command === "switch_branch")).toEqual([]);
  });

  it("names the folder, and looks again on request", async () => {
    await locked();
    const { getByRole, queryByText } = render(Changes);
    const notice = getByRole("status", { name: "Unfinished switch" });
    expect(text(notice)).toContain(repo.summary!.root);
    await fireEvent.click(within(notice).getByRole("button", { name: "Check again" }));
    // The mock's own status has no lock left.
    await waitFor(() => expect(queryByText(/index\.lock/)).toBeNull());
    expect(off(getByRole("button", { name: "Stage all" }))).toBe(false);
  });
});

describe("what to do about left-over files", () => {
  beforeEach(() => openIn("switch-stopped"));

  it("is a list in order, and counts what the button restores", () => {
    const { getByRole } = render(Changes);
    const steps = within(getByRole("status", { name: "Unfinished switch" })).getAllByRole("listitem").map(text);
    expect(steps).toEqual([
      "Unstage 1 file first: M_Sand.uasset.",
      "Restore 2 left-over files. If another program has one of them open, close it there first.",
      "Delete 1 new left-over file in the folder yourself.",
      "1 file may hold somebody's own work: look at it before you change it.",
    ]);
  });

  it("offers Restore for the file itself, and Discard only where it may be somebody's own work", async () => {
    const { getByRole } = render(Changes);
    const names = () =>
      within(getByRole("region", { name: "Diff" })).getAllByRole("button").map(text).filter((n) => /^(Restore|Discard)…$/.test(n));
    changes.select({ path: "Content/Materials/M_Water.uasset", side: "unstaged" });
    await waitFor(() => expect(names()).toEqual(["Restore…"]));
    await fireEvent.click(within(getByRole("region", { name: "Diff" })).getByRole("button", { name: "Restore…" }));
    await waitFor(() => expect(text(document.querySelector("dialog[open]")!)).toContain("Restore 1 left-over file?"));
    changes.select({ path: "Content/Audio/A_River.uasset", side: "unstaged" });
    await waitFor(() => expect(names()).toEqual(["Discard…"]));
  });

  it("is said beside the file itself", async () => {
    const { getByRole } = render(Changes);
    const pane = () => text(getByRole("region", { name: "Diff" }));
    changes.select({ path: "Content/Materials/M_Water.uasset", side: "unstaged" });
    await waitFor(() => expect(pane()).toContain("Left over from a switch that did not finish. Restore it."));
    await waitFor(() => expect(pane()).toContain("Binary file"));
    changes.select({ path: MAP, side: "unstaged" });
    await waitFor(() => expect(pane()).toContain("It is new: delete it in the folder yourself."));
    changes.select({ path: "Content/Audio/A_River.uasset", side: "unstaged" });
    await waitFor(() => expect(pane()).toContain("It may hold somebody's own work: look at it before you change it."));
    changes.select({ path: "Content/Materials/M_Sand.uasset", side: "staged" });
    await waitFor(() => expect(pane()).toContain("It is staged: unstage it, then restore it."));
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    await waitFor(() => expect(pane()).not.toContain("Left over from"));
  });
});

describe("the message about files a pull left", () => {
  it("has a button to Changes everywhere else", async () => {
    await openIn("pull-in-use");
    route.go("history");
    await sync.run("pull");
    const { getByRole, queryByRole } = render(Toast);
    await fireEvent.click(getByRole("button", { name: "Open Changes" }));
    expect(route.current).toBe("changes");
    await waitFor(() => expect(queryByRole("button", { name: "Open Changes" })).toBeNull());
  });

  it("other errors have none", async () => {
    await openIn(null);
    route.go("history");
    toasts.error({ kind: "process", message: "x" });
    expect(render(Toast).queryByRole("button", { name: "Open Changes" })).toBeNull();
  });
});

describe("rows of Assets that could not be read", () => {
  it("say so, without the inner reason", async () => {
    await openIn(null);
    await assets.load();
    const { container, queryByText, getAllByText } = render(Assets);
    failMock("assets_page", { kind: "internal", message: "background task failed: task 214 panicked" });
    const list = container.querySelector<HTMLElement>(".viewport")!;
    list.scrollTop = 20_000;
    await fireEvent.scroll(list);
    await waitFor(() => expect(text(container)).toContain("These rows couldn't be read"));
    expect(text(container)).not.toContain("panicked");
    await waitFor(() => expect(getAllByText("Not read").length).toBeGreaterThan(0));
    expect(queryByText("Reading…")).toBeNull();
  });
});

describe("Branches", () => {
  it("says that the counts are from the last fetch", async () => {
    await openIn(null);
    const { container } = render(Branches);
    expect(text(container)).toContain("Not fetched yet this session: ahead and behind are from the last fetch");
    expect(render(TopBar).getAllByTitle(/as of the last fetch$/).length).toBeGreaterThan(0);
  });

  it("has one main button when the list can't be read", async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    // Opening reads the branches too, for the top bar.
    await waitFor(() => expect(repo.head).not.toBeNull());
    branches.reset();
    failMock("list_branches", { kind: "gix", message: "packed-refs is corrupt" });
    const { getByRole } = render(Branches);
    await waitFor(() => expect(getByRole("button", { name: "Try again" })).toBeTruthy());
    expect(getByRole("button", { name: "New branch" }).className).not.toContain("primary");
  });
});

describe("Sync buttons", () => {
  it("offer Pull while nothing was left", async () => {
    await openIn(null);
    expect(off(render(SyncButtons).getByRole("button", { name: "Pull" }))).toBe(false);
  });
});

describe("a commit message that is not committed yet", () => {
  const summary = (c: HTMLElement) => within(c).getByLabelText("Summary") as HTMLInputElement;

  it("is still there after another screen", async () => {
    await openIn(null);
    const first = render(Changes);
    await fireEvent.input(summary(first.container), { target: { value: "Raise the jump" } });
    await fireEvent.input(within(first.container).getByLabelText("Description"), { target: { value: "By a third" } });
    first.unmount();
    const { container } = render(Changes);
    expect(summary(container).value).toBe("Raise the jump");
    expect((within(container).getByLabelText("Description") as HTMLTextAreaElement).value).toBe("By a third");
  });

  it("belongs to its repository", async () => {
    await openIn(null);
    const { container } = render(Changes);
    await fireEvent.input(summary(container), { target: { value: "Raise the jump" } });
    const here = repo.summary!;
    repo.summary = { ...here, root: "D:/Work/Other" };
    await waitFor(() => expect(summary(container).value).toBe(""));
    repo.summary = here;
    await waitFor(() => expect(summary(container).value).toBe("Raise the jump"));
  });
});

describe("the commit list", () => {
  const stops = (c: HTMLElement) => [...c.querySelectorAll<HTMLElement>("[data-row-button]")].filter((b) => b.tabIndex === 0);

  it("is one Tab stop, which follows the selection", async () => {
    await openIn(null);
    history.reset();
    const { container } = render(History);
    await waitFor(() => expect(stops(container)).toHaveLength(1));
    expect(stops(container)[0].dataset.index).toBe("0");
    await fireEvent.click(stops(container)[0]);
    stops(container)[0].focus();
    await fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    await waitFor(() => expect((document.activeElement as HTMLElement).dataset.index).toBe("1"));
    expect(stops(container)).toEqual([document.activeElement]);
  });
});

describe("a name that may be cut", () => {
  it("is whole in the tooltip of a commit", async () => {
    await openIn(null);
    const { container } = render(History);
    await waitFor(() => expect(container.querySelector(".summary")).not.toBeNull());
    for (const el of container.querySelectorAll<HTMLElement>(".summary")) expect(el.title).toBe(text(el));
  });

  it("is whole in the tooltip of a branch", async () => {
    await openIn(null);
    const { container } = render(Branches);
    await waitFor(() => expect(container.querySelector("[data-branch]")).not.toBeNull());
    for (const el of container.querySelectorAll<HTMLElement>("[data-branch]")) {
      expect(el.querySelector<HTMLElement>(".name")!.title).toBe(el.dataset.branch);
    }
  });

  it("is whole in the tooltip of the current branch", async () => {
    await openIn(null);
    const { getByRole } = render(TopBar);
    expect(getByRole("button", { name: /feature\/hero-level/ }).title).toContain("feature/hero-level");
  });
});

describe("while the last repository opens", () => {
  it.each([
    ["Changes", Changes],
    ["History", History],
    ["Branches", Branches],
    ["Assets", Assets],
  ] as const)("%s does not say that none is open", async (_name, Screen) => {
    repo.close();
    resetMock();
    const list = holdMock("recent_repos");
    const opening = holdMock("open_repo");
    const done = repo.reopenLast();
    const { container } = render(Screen);
    expect(container.textContent).toContain("Opening your repository");
    list();
    await waitFor(() => expect(repo.opening).toBe(true));
    expect(container.textContent).toContain("Opening your repository");
    expect(container.textContent).not.toContain("No repository open");
    opening();
    expect(await done).toBe(true);
  });

  it("says so when there is none", async () => {
    repo.close();
    resetMock();
    failMock("recent_repos", { kind: "io", message: "no list" });
    const { container } = render(Changes);
    expect(await repo.reopenLast()).toBe(false);
    await waitFor(() => expect(container.textContent).toContain("No repository open"));
  });
});

describe("the file filter", () => {
  const label = (c: HTMLElement) => [...c.querySelectorAll(".section-label")].map(text);

  it("ends when another repository opens", async () => {
    await openIn(null);
    changes.filter = "Hero";
    await repo.open(MOCK_ROOT);
    expect(changes.filter).toBe("");
  });

  it("says how much it hides, and stages only what it shows", async () => {
    await openIn(null);
    const { container, getByRole, queryByRole } = render(Changes);
    changes.filter = "Stone";
    await waitFor(() => expect(label(container)).toEqual(["Changes · 1 of 5"]));
    expect(container.textContent).toContain("2 staged files are hidden by the filter");
    expect(queryByRole("button", { name: "Stage all" })).toBeNull();
    await fireEvent.click(getByRole("button", { name: "Stage 1 shown" }));
    await waitFor(() => expect(mockCalls.some((c) => c.command === "stage_all")).toBe(true));
    expect(mockCalls.find((c) => c.command === "stage_all")!.args.paths).toEqual(["Content/Materials/M_Stone.uasset"]);
  });

  it("says when nothing matches, and can be cleared there", async () => {
    await openIn(null);
    const { container, getByRole } = render(Changes);
    changes.filter = "zzzz";
    await waitFor(() => expect(container.textContent).toContain('No file matches "zzzz"'));
    await fireEvent.click(getByRole("button", { name: "Show all files" }));
    expect(changes.filter).toBe("");
    await waitFor(() => expect(label(container)).toEqual(["Staged · 2", "Changes · 5"]));
  });
});
