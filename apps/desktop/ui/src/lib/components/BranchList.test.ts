import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, failMock, mockCalls, resetMock } from "../mock";
import { route } from "../route.svelte";
import { branches } from "../stores/branches.svelte";
import { changes } from "../stores/changes.svelte";
import { repo } from "../stores/repo.svelte";
import TopBar, { branchList } from "./TopBar.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);

async function openList() {
  const view = render(TopBar);
  const button = view.container.querySelector<HTMLElement>("button.branch")!;
  await fireEvent.click(button);
  const field = view.getByRole("combobox", { name: "Find a branch" });
  await waitFor(() => expect(branches.recent.length).toBeGreaterThan(0));
  const names = () => view.getAllByRole("option").map((o) => o.querySelector("bdi")?.textContent);
  const active = () => view.getAllByRole("option").find((o) => o.getAttribute("aria-selected") === "true");
  return { ...view, button, field, names, active };
}

describe("the list under the branch button", () => {
  beforeEach(async () => {
    resetMock();
    branchList.open = false;
    route.go("changes");
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
    await changes.refresh();
  });

  it("has the present branch, then those of before, and leaves out what is gone", async () => {
    const { names, active, field } = await openList();
    expect(document.activeElement).toBe(field);
    expect(names().slice(0, 2)).toEqual(["feature/hero-level", "main"]);
    expect(names()).not.toContain("gone/branch");
    expect(names().slice(-2)).toEqual(["New branch…", "All branches"]);
    expect(active()?.textContent).toContain("main");
  });

  it("switches with Enter and gives the focus back", async () => {
    const { field, button, queryByRole } = await openList();
    await fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(sent("switch_branch")).toHaveLength(1));
    expect(sent("switch_branch")[0]).toMatchObject({ name: "main" });
    expect(queryByRole("combobox")).toBeNull();
    expect(document.activeElement).toBe(button);
  });

  it("shows on Branches why a switch was refused", async () => {
    const { field } = await openList();
    failMock("switch_branch", { kind: "dirty_worktree", message: "changes" });
    await fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(route.current).toBe("branches"));
    expect(branches.blocked?.target).toBe("main");
  });

  it("finds by a part of the name, or offers a new branch", async () => {
    const { field, names, getByText } = await openList();
    await fireEvent.input(field, { target: { value: "MAI" } });
    expect(names()[0]).toBe("main");
    await fireEvent.input(field, { target: { value: "hreo" } });
    expect(getByText("No branch with “hreo” in its name.")).toBeTruthy();
    expect(names()).toEqual(["New branch “hreo”…", "All branches"]);
    await fireEvent.keyDown(field, { key: "Enter" });
    expect([route.current, branches.wanted]).toEqual(["branches", "hreo"]);
  });

  it("switches nothing while git is locked, and says why", async () => {
    const { field, getByRole } = await openList();
    changes.view = { ...changes.view!, unfinished: { ...changes.view!.unfinished, indexLockLeft: true } as never };
    await waitFor(() => expect(getByRole("status").textContent).toContain("index.lock"));
    await fireEvent.keyDown(field, { key: "Enter" });
    expect(sent("switch_branch")).toHaveLength(0);
  });

  it("closes with Esc and with a press elsewhere", async () => {
    const { field, button, queryByRole } = await openList();
    await fireEvent.keyDown(field, { key: "Escape" });
    expect(queryByRole("combobox")).toBeNull();
    await fireEvent.click(button);
    await fireEvent.pointerDown(document.body);
    expect(queryByRole("combobox")).toBeNull();
  });
});
