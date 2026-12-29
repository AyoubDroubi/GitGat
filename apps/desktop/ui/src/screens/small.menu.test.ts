import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { closeMenu } from "../lib/menu";
import { MOCK_ROOT, mockCalls, resetMock } from "../lib/mock";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Changes from "./Changes.svelte";
import History from "./History.svelte";
import RepoFiles from "./RepoFiles.svelte";
import Repositories from "./Repositories.svelte";

const items = () => [...document.querySelectorAll<HTMLElement>(".ctx .ctx-item")];
const nameOf = (e: Element) => e.querySelector("bdi")!.textContent;
const labels = () =>
  [...(document.querySelector(".ctx")?.children ?? [])].map((e) => (e.className === "ctx-sep" ? "—" : nameOf(e)));
const pick = (label: string) => fireEvent.click(items().find((e) => nameOf(e) === label)!);
const writeText = vi.fn(async (_: string) => {});

beforeEach(async () => {
  writeText.mockClear();
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  resetMock();
  history.reset();
  await repo.open(MOCK_ROOT);
  await repo.refreshHead();
  await repo.loadRecents();
});
afterEach(() => closeMenu(false));

describe("a recent repository", () => {
  it("has a menu, also when its folder is missing", async () => {
    const { getByText } = render(Repositories);
    const gone = repo.recents.find((r) => !r.exists)!;
    await fireEvent.contextMenu(getByText(gone.name));
    expect(labels()).toEqual(["Locate…", "—", "Copy full path", "—", "Remove from recents"]);
    await pick("Copy full path");
    expect(writeText).toHaveBeenLastCalledWith(gone.path);
    await fireEvent.contextMenu(getByText(gone.name));
    await pick("Remove from recents");
    await waitFor(() => expect(mockCalls).toContainEqual({ command: "remove_recent", args: { path: gone.path } }));
  });

  it("can be opened from its menu, and copied with Ctrl+C", async () => {
    const { getByText } = render(Repositories);
    const other = repo.recents.find((r) => r.exists && r.path !== repo.summary?.root)!;
    const button = getByText(other.name).closest("button")!;
    await fireEvent.contextMenu(button);
    expect(labels()).toEqual(["Open", "—", "Copy full path", "—", "Remove from recents"]);
    closeMenu(false);
    await fireEvent.keyDown(button, { key: "c", code: "KeyC", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith(other.path);
  });
});

describe("a recent repository on the empty Changes screen", () => {
  it("has the same menu and key", async () => {
    repo.close();
    await repo.loadRecents();
    const { getByText } = render(Changes);
    const first = repo.recents.find((r) => r.exists)!;
    const button = getByText(first.name).closest("button")!;
    await fireEvent.contextMenu(button);
    expect(labels()).toEqual(["Open", "—", "Copy full path", "—", "Remove from recents"]);
    closeMenu(false);
    await fireEvent.keyDown(button, { key: "c", code: "KeyC", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith(first.path);
  });
});

describe("a row of Repository files", () => {
  it("has a menu only when the file is there", async () => {
    const { findByText } = render(RepoFiles);
    const readme = await findByText("README.md", { selector: "li bdi" });
    await fireEvent.contextMenu(readme);
    expect(labels()).toEqual(["Open", "Show in Explorer", "—", "Copy path", "Copy full path"]);
    closeMenu(false);
    const name = readme.closest("button")!;
    await fireEvent.keyDown(name, { key: "c", code: "KeyC", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith("README.md");
    await fireEvent.keyDown(name, { key: "F10", shiftKey: true });
    expect(labels()).toContain("Show in Explorer");
    closeMenu(false);
    await fireEvent.click(name);
    await waitFor(() => expect(mockCalls).toContainEqual(expect.objectContaining({ command: "open_file", args: { path: "README.md" } })));
    await fireEvent.contextMenu(await findByText(".gitignore", { selector: "li bdi" }));
    expect(labels()).toEqual([]);
  });
});

describe("the files of a commit", () => {
  it("End goes to the last file and Home to the first", async () => {
    const { container, findByRole } = render(History);
    await fireEvent.click(await findByRole("button", { name: /Merge PR 142/ }));
    const file = (at: number) => container.querySelector<HTMLElement>(`[data-file="${at}"]`);
    await waitFor(() => expect(file(1)).not.toBeNull());
    file(1)!.focus();
    await fireEvent.keyDown(file(1)!, { key: "Home" });
    await waitFor(() => expect(document.activeElement).toBe(file(0)));
    await fireEvent.keyDown(file(0)!, { key: "End" });
    await waitFor(() => expect(Number((document.activeElement as HTMLElement).dataset.file)).toBeGreaterThan(0));
    const last = Number((document.activeElement as HTMLElement).dataset.file);
    expect(file(last + 1)).toBeNull();
    await fireEvent.keyDown(document.activeElement!, { key: "PageUp" });
    await waitFor(() => expect(Number((document.activeElement as HTMLElement).dataset.file)).toBeLessThan(last));
    file(0)!.focus();
    await fireEvent.keyDown(file(0)!, { key: "PageDown" });
    await waitFor(() => expect(Number((document.activeElement as HTMLElement).dataset.file)).toBeGreaterThan(0));
  });

  it("an asset can be copied by its name in Unreal", async () => {
    const { findByRole, container } = render(History);
    await fireEvent.click(await findByRole("button", { name: /Merge PR 142/ }));
    const file = await waitFor(() => {
      const found = container.querySelector<HTMLElement>('[data-file][title="Content/Blueprints/AI/BP_Enemy_Archer.uasset"]');
      expect(found).toBeTruthy();
      return found!;
    });
    await fireEvent.contextMenu(file);
    await pick("Copy Unreal path");
    expect(writeText).toHaveBeenLastCalledWith("/Game/Blueprints/AI/BP_Enemy_Archer");
  });
});
