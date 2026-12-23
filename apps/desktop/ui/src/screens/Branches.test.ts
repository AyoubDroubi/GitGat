import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, mockCalls, mockClean, resetMock } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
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

  it("lists local branches with the current one highlighted and ahead/behind chips", async () => {
    const { container, getByText } = await shown();
    const current = rowOf(container, "feature/hero-level");
    expect(current.classList.contains("current")).toBe(true);
    expect(current.textContent).toContain("Current");
    expect(within(current).getByLabelText("2 ahead")).toBeTruthy();
    expect(within(current).getByRole("button", { name: "Push" })).toBeTruthy();
    expect(within(rowOf(container, "main")).getByLabelText("2 behind")).toBeTruthy();
    expect(within(rowOf(container, "spike/lumen-settings")).getByRole("button", { name: "Publish" })).toBeTruthy();
    expect(getByText("Safe by default")).toBeTruthy();
    // Remote branches without a local copy, with Check out.
    const remote = rowOf(container, "origin/feature/archer-ai");
    expect(within(remote).getByRole("button", { name: "Check out" })).toBeTruthy();
    expect(rowOf(container, "origin/main")).toBeNull();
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
    await fireEvent.click(within(rowOf(container, "fix/stairs-collision")).getByRole("button", { name: "Delete" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#delete-branch")!;
    expect(dialog.hasAttribute("open")).toBe(true);
    expect(dialog.textContent).toContain("fix/stairs-collision");
    expect(document.activeElement?.textContent?.trim()).toBe("Cancel");
    expect(mockCalls.some((c) => c.command === "delete_branch")).toBe(false);
    await fireEvent.click(within(dialog).getByRole("button", { name: "Delete branch" }));
    await waitFor(() => expect(rowOf(container, "fix/stairs-collision")).toBeNull());
  });

  it("New branch shows the backend's invalid name message inline", async () => {
    const { container, getByRole } = await shown();
    await fireEvent.click(getByRole("button", { name: "New branch" }));
    const dialog = container.querySelector<HTMLDialogElement>("dialog#new-branch")!;
    expect(dialog.textContent).toContain("feature/hero-level");
    const input = within(dialog).getByLabelText("Branch name") as HTMLInputElement;
    await fireEvent.input(input, { target: { value: "bad name" } });
    await fireEvent.click(within(dialog).getByRole("button", { name: "Create branch" }));
    await waitFor(() => expect(within(dialog).getByRole("alert").textContent).toContain("not a valid branch name"));
    expect(dialog.hasAttribute("open")).toBe(true);

    await fireEvent.input(input, { target: { value: "feature/lighting" } });
    await fireEvent.click(within(dialog).getByRole("button", { name: "Create branch" }));
    await waitFor(() => expect(rowOf(container, "feature/lighting")).not.toBeNull());
    expect(mockCalls.find((c) => c.command === "create_branch")?.args).toEqual({
      name: "bad name",
      start: "feature/hero-level",
    });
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
    const del = buttons.find((b) => b.textContent?.trim() === "Delete")!;
    expect(del.classList.contains("primary-soft")).toBe(true);
    expect(buttons.some((b) => b.textContent?.trim() === "Publish")).toBe(true);
  });

  it("shows the tip commit subject on local rows", async () => {
    const { container } = await shown();
    expect(rowOf(container, "main").textContent).toContain("chore(level): block out hero arena");
  });
});
