// How the states of states.test.ts (stores) look on the screens.
import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it, vi } from "vitest";
import Toast from "../lib/components/Toast.svelte";
import TopBar from "../lib/components/TopBar.svelte";
import { MOCK_ROOT, mockGitCase, resetMock } from "../lib/mock";
import type { MockGitCase } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Branches from "./Branches.svelte";
import Changes from "./Changes.svelte";

async function openIn(which: MockGitCase | null) {
  resetMock();
  toasts.clear();
  changes.filter = "";
  mockGitCase(which);
  await repo.open(MOCK_ROOT);
  await Promise.all([changes.refresh(), repo.refreshHead(), branches.refresh()]);
}

const text = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, " ").trim();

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
    expect(text(container.querySelector("#new-branch"))).toContain("Starts from the commit you are on");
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

describe("long errors", () => {
  it("show file names as a list and stay until dismissed", async () => {
    await openIn("switch-in-use");
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { container, getByRole } = render(Toast);
      await branches.switchTo("main");
      await vi.advanceTimersByTimeAsync(60_000);
      const items = [...container.querySelectorAll("li")];
      expect(items).toHaveLength(11);
      expect(text(items[0])).toMatch(/MI_CanyonRock_Weathered_01\.uasset$/);
      expect(text(items[10])).toBe("and 4 more");
      expect(text(container)).toContain("Close that program");
      expect(container.textContent).not.toContain("`");
      await fireEvent.click(getByRole("button", { name: "Dismiss" }));
      expect(toasts.items).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });
});
