import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, answerMock, holdMock, mockCalls, mockClean, resetMock } from "../lib/mock";
import { closeMenu } from "../lib/menu";
import { route } from "../lib/route.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { sync } from "../lib/stores/sync.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Branches from "./Branches.svelte";

async function shown() {
  const view = render(Branches);
  await waitFor(() => expect(view.getByText("Local · 4")).toBeTruthy());
  return view;
}

const rowOf = (container: HTMLElement, name: string) =>
  container.querySelector<HTMLElement>(`[data-branch="${name}"]`)!;

describe("Branches screen", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    branches.reset();
    await repo.open(MOCK_ROOT);
    await changes.refresh();
    await repo.refreshHead();
    route.go("branches");
  });

  it("offers to bring the default branch into the present one, and any other", async () => {
    const { container } = await shown();
    const labels = () => [...document.querySelectorAll(".ctx .ctx-item bdi")].map((e) => e.textContent);
    await fireEvent.contextMenu(rowOf(container, "feature/hero-level").querySelector("[data-row-button]")!);
    expect(labels()).toContain("Update from main…");
    await fireEvent.contextMenu(rowOf(container, "main").querySelector("[data-row-button]")!);
    expect(labels()).toContain("Bring into feature/hero-level…");
    expect(labels()).not.toContain("Update from main…");
    closeMenu(false);
  });

  it("lists local branches with the current one highlighted and ahead/behind chips", async () => {
    const { container, getByText } = await shown();
    const current = rowOf(container, "feature/hero-level");
    expect(current.classList.contains("current")).toBe(true);
    expect(current.textContent).toContain("Current");
    expect(within(current).getByLabelText("2 ahead")).toBeTruthy();
    expect(within(current).getByRole("button", { name: "Push" })).toBeTruthy();
    expect(within(rowOf(container, "main")).getByLabelText("2 behind")).toBeTruthy();
    expect(within(rowOf(container, "spike/lumen-settings")).getByRole("button", { name: "Publish" })).toBeTruthy();
    expect(getByText("Gate never force-pushes, and it keeps a branch that is not merged.")).toBeTruthy();
    expect(container.textContent).not.toMatch(/safe by default/i);
    // Remote branches without a local copy, with Check out.
    const remote = rowOf(container, "origin/feature/archer-ai");
    expect(within(remote).getByRole("button", { name: "Check out" })).toBeTruthy();
    expect(rowOf(container, "origin/main")).toBeNull();
    // The second line is cut in a narrow window: its tooltip has all of it.
    for (const row of [current, remote]) {
      const meta = row.querySelector<HTMLElement>(".meta")!;
      expect(meta.title).toBe(meta.textContent!.replace(/\s+/g, " ").trim());
    }
  });

  it("shows the blocked-switch alert on dirty_worktree, linking to Changes", async () => {
    const { container, getByRole } = await shown();
    await fireEvent.click(within(rowOf(container, "main")).getByRole("button", { name: "Switch" }));
    const alert = await waitFor(() => getByRole("alert"));
    expect(alert.textContent).toContain("Can't switch to main yet");
    expect(alert.textContent).toContain("uncommitted changes on feature/hero-level");
    await fireEvent.click(within(alert).getByRole("button", { name: "Go to Changes" }));
    expect(route.current).toBe("changes");
  });

  it("Enter on a branch row switches to it", async () => {
    // A clean tree: the switch goes through.
    mockClean();
    const { container } = await shown();
    const main = within(rowOf(container, "main")).getByRole("button", { name: /^main/ });
    main.focus();
    mockCalls.length = 0;
    await fireEvent.keyDown(main, { key: "Enter" });
    await waitFor(() => expect(mockCalls.some((c) => c.command === "switch_branch")).toBe(true));
    expect(mockCalls.find((c) => c.command === "switch_branch")?.args).toEqual({ name: "main" });
  });

  it("a click selects a branch, a double click switches to it", async () => {
    mockClean();
    const { container } = await shown();
    const main = within(rowOf(container, "main")).getByRole("button", { name: /^main/ });
    mockCalls.length = 0;
    await fireEvent.click(main);
    expect(rowOf(container, "main").classList.contains("selected")).toBe(true);
    expect(mockCalls.some((c) => c.command === "switch_branch")).toBe(false);
    const release = holdMock("switch_branch");
    await fireEvent.dblClick(main);
    await waitFor(() => expect(within(rowOf(container, "main")).getByText("Switching…")).toBeTruthy());
    release();
    await waitFor(() => expect(repo.summary?.branch).toBe("main"));
  });

  it("neither Enter nor a double click switches while a fetch runs, or to the current branch", async () => {
    mockClean();
    const { container } = await shown();
    const row = (name: string) => rowOf(container, name).querySelector<HTMLElement>("[data-row-button]")!;
    mockCalls.length = 0;
    await fireEvent.dblClick(row("feature/hero-level"));
    const release = holdMock("fetch");
    const fetching = sync.run("fetch");
    await fireEvent.keyDown(row("main"), { key: "Enter" });
    await fireEvent.dblClick(row("main"));
    // A call that should not come needs time to come.
    await new Promise((r) => setTimeout(r, 50));
    expect(mockCalls.some((c) => c.command === "switch_branch")).toBe(false);
    release();
    await fetching;
  });

  it("End, Home and Delete work on the list", async () => {
    const { container, getByRole } = await shown();
    const rows = () => [...container.querySelectorAll<HTMLElement>("[data-row-button]")];
    rows()[0].focus();
    await fireEvent.keyDown(rows()[0], { key: "End" });
    await waitFor(() => expect(document.activeElement).toBe(rows().at(-1)));
    await fireEvent.keyDown(document.activeElement!, { key: "Home" });
    await waitFor(() => expect(document.activeElement).toBe(rows()[0]));
    // A page is longer than this list.
    await fireEvent.keyDown(rows()[0], { key: "PageDown" });
    await waitFor(() => expect(document.activeElement).not.toBe(rows()[0]));
    for (let i = 0; i < 20; i++) await fireEvent.keyDown(document.activeElement!, { key: "PageUp" });
    await waitFor(() => expect(document.activeElement).toBe(rows()[0]));
    // The current branch can't be deleted.
    await fireEvent.keyDown(rows()[0], { key: "Delete" });
    expect(container.querySelector("dialog[open]")).toBeNull();
    const main = rowOf(container, "main").querySelector<HTMLElement>("[data-row-button]")!;
    await fireEvent.keyDown(main, { key: "Delete" });
    await waitFor(() => expect(getByRole("dialog").textContent).toContain("main"));
  });

  it("ArrowDown moves the focus to the next branch", async () => {
    const { container } = await shown();
    const first = within(rowOf(container, "feature/hero-level")).getByRole("button", {
      name: /^feature\/hero-level/,
    });
    first.focus();
    await fireEvent.keyDown(first, { key: "ArrowDown" });
    expect(document.activeElement?.closest("[data-branch]")?.getAttribute("data-branch")).toBe(
      "fix/stairs-collision",
    );
  });

  it("Delete asks for confirmation first, Cancel focused", async () => {
    const { container } = await shown();
    await fireEvent.click(within(rowOf(container, "fix/stairs-collision")).getByRole("button", { name: "Delete…" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#delete-branch")!;
    expect(dialog.hasAttribute("open")).toBe(true);
    expect(dialog.textContent).toContain("fix/stairs-collision");
    expect(document.activeElement?.textContent?.trim()).toBe("Cancel");
    expect(mockCalls.some((c) => c.command === "delete_branch")).toBe(false);
    await fireEvent.click(within(dialog).getByRole("button", { name: "Delete branch" }));
    await waitFor(() => expect(rowOf(container, "fix/stairs-collision")).toBeNull());
  });

  it("closing New branch while it is created leaves the branch, and does not switch to it", async () => {
    const { container, getByRole } = await shown();
    await fireEvent.click(getByRole("button", { name: "New branch" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#new-branch")!;
    await fireEvent.input(within(dialog).getByLabelText("Branch name"), { target: { value: "feature/lighting" } });
    const release = holdMock("create_branch");
    await fireEvent.click(within(dialog).getByRole("button", { name: "Create branch" }));
    await fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    release();
    await waitFor(() => expect(rowOf(container, "feature/lighting")).not.toBeNull());
    await waitFor(() => expect(branches.busy).toBe(false));
    expect(mockCalls.filter((c) => c.command === "switch_branch")).toEqual([]);
  });

  it("says elsewhere that a branch was not created once its dialog is closed", async () => {
    const { container, getByRole } = await shown();
    await fireEvent.click(getByRole("button", { name: "New branch" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#new-branch")!;
    await fireEvent.input(within(dialog).getByLabelText("Branch name"), { target: { value: "main" } });
    const release = holdMock("create_branch");
    await fireEvent.click(within(dialog).getByRole("button", { name: "Create branch" }));
    await fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    release();
    await waitFor(() => expect(toasts.items.some((t) => /main was not created/.test(t.message))).toBe(true));
  });

  it("New branch shows the backend's message inline", async () => {
    const { container, getByRole } = await shown();
    await fireEvent.click(getByRole("button", { name: "New branch" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#new-branch")!;
    expect(dialog.textContent).toContain("feature/hero-level");
    const input = within(dialog).getByLabelText("Branch name") as HTMLInputElement;
    await fireEvent.input(input, { target: { value: "main" } });
    await fireEvent.click(within(dialog).getByRole("button", { name: "Create branch" }));
    await waitFor(() => expect(within(dialog).getByRole("alert").textContent).toContain("already exists"));
    expect(dialog.hasAttribute("open")).toBe(true);

    await fireEvent.input(input, { target: { value: "feature/lighting" } });
    await fireEvent.click(within(dialog).getByRole("button", { name: "Create branch" }));
    await waitFor(() => expect(rowOf(container, "feature/lighting")).not.toBeNull());
    expect(mockCalls.find((c) => c.command === "create_branch")?.args).toEqual({
      name: "main",
      start: "feature/hero-level",
    });
  });

  it("New branch starts where the person says, with a name that Git takes, and is opened", async () => {
    mockClean();
    const { container, getByRole } = await shown();
    await fireEvent.click(getByRole("button", { name: "New branch" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#new-branch")!;
    await fireEvent.input(within(dialog).getByLabelText("Branch name"), { target: { value: "feature/hero door" } });
    expect(dialog.textContent).toContain("Will be named feature/hero-door");
    await fireEvent.change(within(dialog).getByLabelText("Start from"), { target: { value: "main" } });
    await fireEvent.click(within(dialog).getByRole("button", { name: "Create branch" }));
    await waitFor(() => expect(mockCalls.find((c) => c.command === "switch_branch")?.args).toEqual({ name: "feature/hero-door" }));
    expect(mockCalls.find((c) => c.command === "create_branch")?.args).toEqual({ name: "feature/hero-door", start: "main" });
  });

  it("New branch stays where it is without the tick", async () => {
    const { container, getByRole } = await shown();
    await fireEvent.click(getByRole("button", { name: "New branch" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#new-branch")!;
    await fireEvent.input(within(dialog).getByLabelText("Branch name"), { target: { value: "later" } });
    await fireEvent.click(within(dialog).getByLabelText("Switch to it"));
    await fireEvent.click(within(dialog).getByRole("button", { name: "Create branch" }));
    await waitFor(() => expect(rowOf(container, "later")).not.toBeNull());
    expect(mockCalls.some((c) => c.command === "switch_branch")).toBe(false);
  });

  it("renames a branch, and says why it can't", async () => {
    const { container } = await shown();
    await fireEvent.contextMenu(within(rowOf(container, "spike/lumen-settings")).getAllByRole("button")[0]);
    const entry = [...document.querySelectorAll<HTMLElement>(".ctx-item")].find((e) => e.textContent === "Rename…")!;
    await fireEvent.click(entry);
    const dialog = container.querySelector<HTMLDialogElement>("dialog#rename-branch")!;
    await waitFor(() => expect(dialog.hasAttribute("open")).toBe(true));
    const input = within(dialog).getByLabelText("New name") as HTMLInputElement;
    expect(input.value).toBe("spike/lumen-settings");
    await fireEvent.input(input, { target: { value: "main" } });
    await fireEvent.click(within(dialog).getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(within(dialog).getByRole("alert").textContent).toContain("already exists"));
    await fireEvent.input(input, { target: { value: "spike/light" } });
    await fireEvent.click(within(dialog).getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(rowOf(container, "spike/light")).not.toBeNull());
    expect(rowOf(container, "spike/lumen-settings")).toBeNull();
    expect(dialog.hasAttribute("open")).toBe(false);
  });

  it("cleans up only the merged branches that are ticked", async () => {
    const { container, getByRole } = await shown();
    answerMock("merged_branches")([
      { name: "fix/stairs-collision", time: 1_798_000_000 },
      { name: "spike/lumen-settings", time: 1_797_000_000 },
    ]);
    await fireEvent.click(getByRole("button", { name: "Clean up…" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#clean-up")!;
    const button = await waitFor(() => within(dialog).getByRole("button", { name: "Delete 2 branches" }));
    expect(button).toBeTruthy();
    await fireEvent.click(within(dialog).getByRole("checkbox", { name: /lumen-settings/ }));
    await fireEvent.click(within(dialog).getByRole("button", { name: "Delete 1 branch" }));
    await waitFor(() => expect(rowOf(container, "fix/stairs-collision")).toBeNull());
    expect(mockCalls.find((c) => c.command === "delete_merged")?.args).toEqual({ names: ["fix/stairs-collision"] });
    expect(rowOf(container, "spike/lumen-settings")).not.toBeNull();
  });

  it("Check out creates a tracking local branch, then switches", async () => {
    mockClean();
    const { container } = await shown();
    mockCalls.length = 0;
    await fireEvent.click(
      within(rowOf(container, "origin/feature/archer-ai")).getByRole("button", { name: "Check out" }),
    );
    await waitFor(() => expect(mockCalls.some((c) => c.command === "switch_branch")).toBe(true));
    const calls = mockCalls.filter((c) => c.command === "create_branch" || c.command === "switch_branch");
    expect(calls.map((c) => [c.command, c.args])).toEqual([
      ["create_branch", { name: "feature/archer-ai", start: "origin/feature/archer-ai" }],
      ["switch_branch", { name: "feature/archer-ai" }],
    ]);
  });
});

describe("Branches with a gone upstream", () => {
  beforeEach(async () => {
    resetMock();
    branches.reset();
    await repo.open(MOCK_ROOT);
    await changes.refresh();
    await repo.refreshHead();
  });

  it("marks the gone upstream, offers Delete first and Publish second", async () => {
    const { container } = await shown();
    const gone = rowOf(container, "fix/stairs-collision");
    expect(gone.textContent).toContain("upstream gone");
    const buttons = within(gone).getAllByRole("button").filter((b) => !b.hasAttribute("data-row-button"));
    const del = buttons.find((b) => b.textContent?.trim() === "Delete…")!;
    expect(del.classList.contains("primary-soft")).toBe(true);
    expect(buttons.some((b) => b.textContent?.trim() === "Publish")).toBe(true);
  });

  it("shows the tip commit subject on local rows", async () => {
    const { container } = await shown();
    expect(rowOf(container, "main").textContent).toContain("chore(level): block out hero arena");
  });
});

describe("Branches say why a button is off", () => {
  beforeEach(async () => {
    resetMock();
    branches.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("while a fetch runs", async () => {
    const release = holdMock("fetch");
    const { findAllByRole } = render(Branches);
    const [first] = (await findAllByRole("button", { name: "Switch" })) as HTMLButtonElement[];
    const fetching = sync.run("fetch");
    await waitFor(() => expect(first.disabled).toBe(true));
    expect(first.title).toBe("Wait until the fetch is done");
    release();
    await fetching;
    await waitFor(() => expect(first.title).toBe(""));
  });
});
