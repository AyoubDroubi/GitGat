import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { closeMenu } from "../lib/menu";
import { MOCK_ROOT, mockCalls, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Changes from "./Changes.svelte";

const items = () => [...document.querySelectorAll<HTMLElement>(".ctx .ctx-item")];
const nameOf = (e: Element) => e.querySelector("bdi")!.textContent;
const pick = (label: string) => fireEvent.click(items().find((e) => nameOf(e) === label)!);
const writeText = vi.fn(async (_: string) => {});
const paths = () => changes.several.map((e) => e.path);
const sent = (command: string) => mockCalls.filter((c) => c.command === command);

async function screen() {
  const view = render(Changes);
  await waitFor(() => expect(view.getByText("Changes · 5")).toBeTruthy());
  const all = changes.unstaged.map((e) => e.path);
  const row = (path: string, side = "unstaged") =>
    view.container.querySelector<HTMLElement>(`[data-key="${side}:${path}"] [data-row-button]`)!;
  return { ...view, all, row };
}

beforeEach(async () => {
  writeText.mockClear();
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  resetMock();
  changes.filter = "";
  await repo.open(MOCK_ROOT);
  await changes.refresh();
});
afterEach(() => closeMenu(false));

describe("several files", () => {
  it("Ctrl+click adds and takes away, a plain click starts again", async () => {
    const { all, row } = await screen();
    await fireEvent.click(row(all[0]));
    expect(paths()).toEqual([]);
    await fireEvent.click(row(all[2]), { ctrlKey: true });
    expect(paths()).toEqual([all[0], all[2]]);
    expect(row(all[0]).getAttribute("aria-pressed")).toBe("true");
    expect(row(all[1]).getAttribute("aria-pressed")).toBe("false");
    await fireEvent.click(row(all[1]), { ctrlKey: true });
    await fireEvent.click(row(all[0]), { ctrlKey: true });
    expect(paths()).toEqual([all[1], all[2]]);
    await fireEvent.click(row(all[3]));
    expect(paths()).toEqual([]);
    expect(changes.selected?.path).toBe(all[3]);
    expect(row(all[3]).hasAttribute("aria-pressed")).toBe(false);
  });

  it("Escape goes back from the changes of a file to its row", async () => {
    const { all, row, getByRole } = await screen();
    await fireEvent.click(row(all[1]));
    const pane = getByRole("region", { name: "Diff" });
    await fireEvent.keyDown(pane.querySelector("button")!, { key: "Escape" });
    await waitFor(() => expect(document.activeElement).toBe(row(all[1])));
  });

  it("Shift reaches from the first one, by mouse and by key, and stays in its section", async () => {
    const { all, row } = await screen();
    await fireEvent.click(row(all[1]));
    await fireEvent.click(row(all[3]), { shiftKey: true });
    expect(paths()).toEqual(all.slice(1, 4));
    await fireEvent.keyDown(row(all[3]), { key: "ArrowUp", shiftKey: true });
    expect(paths()).toEqual(all.slice(1, 3));
    await waitFor(() => expect(document.activeElement).toBe(row(all[2])));
    await fireEvent.keyDown(row(all[2]), { key: "Home", shiftKey: true });
    expect(paths()).toEqual(all.slice(0, 2));
    await fireEvent.keyDown(row(all[0]), { key: "ArrowUp", shiftKey: true });
    expect(paths()).toEqual(all.slice(0, 2));
    // A file of the other section starts again: one action cannot mean both.
    const staged = changes.staged[0].path;
    await fireEvent.click(row(staged, "staged"), { ctrlKey: true });
    expect(paths()).toEqual([]);
    expect(changes.selected).toEqual({ path: staged, side: "staged" });
  });

  it("Ctrl+A takes the section, also with an Arabic layout, and Escape goes back to one", async () => {
    const { all, row, getByText } = await screen();
    await fireEvent.click(row(all[1]));
    await fireEvent.keyDown(row(all[1]), { key: "ش", code: "KeyA", ctrlKey: true });
    expect(paths()).toEqual(all);
    expect(getByText("5 files selected")).toBeTruthy();
    await fireEvent.keyDown(row(all[1]), { key: "Escape" });
    expect(paths()).toEqual([]);
    expect(changes.selected?.path).toBe(all[1]);
  });

  it("Space stages them all, without a locked one, and goes on to the next file", async () => {
    const { all, row } = await screen();
    const locked = changes.unstaged.find((e) => e.lockOwner)!.path;
    const free = all.filter((p) => p !== locked);
    await fireEvent.click(row(free[0]));
    await fireEvent.click(row(free[1]), { ctrlKey: true });
    await fireEvent.click(row(locked), { ctrlKey: true });
    await fireEvent.keyDown(row(locked), { key: " " });
    await waitFor(() => expect(sent("stage_all")).toHaveLength(1));
    expect(sent("stage_all")[0].args.paths).toEqual([free[0], free[1]]);
    await waitFor(() => expect(changes.staged.map((e) => e.path)).toEqual(expect.arrayContaining([free[0], free[1]])));
    expect(paths()).toEqual([]);
    await waitFor(() => expect(changes.selected?.side).toBe("unstaged"));
  });

  it("a staged group is unstaged together", async () => {
    const { row, getByRole } = await screen();
    const staged = changes.staged.map((e) => e.path);
    await fireEvent.click(row(staged[0], "staged"));
    await fireEvent.keyDown(row(staged[0], "staged"), { key: "a", code: "KeyA", ctrlKey: true });
    expect(paths()).toEqual(staged);
    await fireEvent.click(getByRole("button", { name: `Unstage ${staged.length} files` }));
    await waitFor(() => expect(changes.staged).toEqual([]));
    expect(sent("unstage_paths")[0].args.paths).toEqual(staged);
  });

  it("the menu speaks of all of them, and leaves new files out of Discard", async () => {
    const { all, row, container } = await screen();
    const fresh = changes.unstaged.find((e) => e.unstaged === "?")!.path;
    await fireEvent.click(row(all[0]));
    await fireEvent.keyDown(row(all[0]), { key: "a", code: "KeyA", ctrlKey: true });
    await fireEvent.contextMenu(row(all[1]));
    expect(paths()).toEqual(all);
    expect(items().map(nameOf)).toEqual([
      "Stage 4 files",
      "Discard changes to 4 files…",
      "Show in Explorer",
      "Copy 5 paths",
      "Copy 5 full paths",
    ]);
    await pick("Copy 5 paths");
    expect(writeText).toHaveBeenLastCalledWith(all.join("\n"));
    await fireEvent.contextMenu(row(all[1]));
    await pick("Discard changes to 4 files…");
    const dialog = await waitFor(() => container.ownerDocument.querySelector("dialog[open]")!);
    expect(dialog.textContent!.replace(/\s+/g, " ")).toContain("Discard changes to 4 files?");
    expect(dialog.textContent).not.toContain(fresh);
    expect(sent("discard_paths")).toEqual([]);
  });

  it("a right click on another file is about that file", async () => {
    const { all, row } = await screen();
    await fireEvent.click(row(all[0]));
    await fireEvent.click(row(all[1]), { ctrlKey: true });
    await fireEvent.contextMenu(row(all[3]));
    expect(paths()).toEqual([]);
    expect(changes.selected?.path).toBe(all[3]);
  });

  it("Ctrl+C copies every path, and what the filter hides is not touched", async () => {
    const { all, row } = await screen();
    await fireEvent.click(row(all[0]));
    await fireEvent.keyDown(row(all[0]), { key: "a", code: "KeyA", ctrlKey: true });
    await fireEvent.keyDown(row(all[0]), { key: "c", code: "KeyC", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith(all.join("\n"));
    changes.filter = all[0];
    await waitFor(() => expect(paths()).toEqual([]));
  });
});
