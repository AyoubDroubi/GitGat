import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { closeMenu } from "../lib/menu";
import { MOCK_ROOT, resetMock } from "../lib/mock";
import { commitDescription } from "../lib/api";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import History from "./History.svelte";

const MERGE = "Merge PR 142: Archer AI patrol routes";
const menu = () => document.querySelector<HTMLElement>(".ctx");
const labels = () => [...(menu()?.children ?? [])].map((e) => (e.className === "ctx-sep" ? "—" : e.querySelector("bdi")!.textContent));
const pick = (label: string) =>
  fireEvent.click([...menu()!.querySelectorAll(".ctx-item")].find((e) => e.querySelector("bdi")!.textContent === label)!);

describe("History menus", () => {
  const writeText = vi.fn(async (_: string) => {});
  beforeEach(async () => {
    writeText.mockClear();
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    resetMock();
    history.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });
  afterEach(() => closeMenu(false));

  it("a right click on a commit selects it and offers its id and message", async () => {
    const { findByRole } = render(History);
    const row = await findByRole("button", { name: new RegExp(MERGE) });
    await fireEvent.contextMenu(row);
    expect(history.selected?.summary).toBe(MERGE);
    expect(labels()).toEqual(["Copy commit ID", "Copy message", "—", "New branch from here…", "New tag here…", "—", "Revert this commit…"]);
    await pick("Copy commit ID");
    expect(writeText).toHaveBeenLastCalledWith(history.selected!.id);
  });

  it("copies the whole message, also when only the title is listed", async () => {
    const { findByRole } = render(History);
    await findByRole("button", { name: new RegExp(MERGE) });
    let at = -1;
    let text = "";
    for (const [i, r] of history.rows.entries()) {
      text = await commitDescription(r.id);
      if (text) {
        at = i;
        break;
      }
    }
    expect(at).toBeGreaterThanOrEqual(0);
    await fireEvent.contextMenu(document.querySelector(`[data-index="${at}"]`)!);
    await pick("Copy message");
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith(`${history.rows[at].summary}\n\n${text}`));
  });

  it("Ctrl+C on a commit copies its id, but leaves selected text to Windows", async () => {
    const { findByRole } = render(History);
    const row = await findByRole("button", { name: new RegExp(MERGE) });
    await fireEvent.click(row);
    row.focus();
    await fireEvent.keyDown(row, { key: "c", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith(history.selected!.id);
    writeText.mockClear();
    getSelection()!.selectAllChildren(document.body);
    await fireEvent.keyDown(row, { key: "c", ctrlKey: true });
    expect(writeText).not.toHaveBeenCalled();
    getSelection()!.removeAllRanges();
  });

  it("a file of a commit offers its two paths, by key too", async () => {
    const { findByRole } = render(History);
    await fireEvent.click(await findByRole("button", { name: new RegExp(MERGE) }));
    const file = await findByRole("button", { name: /ArcherAIController.cpp/ });
    await fireEvent.contextMenu(file);
    // Not Open: that would show the file of today, not of the commit.
    expect(labels()).toEqual(["File history", "Show in Explorer", "—", "Copy path", "Copy full path"]);
    await pick("Copy full path");
    expect(writeText).toHaveBeenLastCalledWith(`${MOCK_ROOT}\\Source\\Shafaq\\ArcherAIController.cpp`);
    file.focus();
    await fireEvent.keyDown(file, { key: "c", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith("Source/Shafaq/ArcherAIController.cpp");
    await fireEvent.keyDown(file, { key: "C", ctrlKey: true, shiftKey: true });
    expect(writeText).toHaveBeenLastCalledWith(`${MOCK_ROOT}\\Source\\Shafaq\\ArcherAIController.cpp`);
  });
});
