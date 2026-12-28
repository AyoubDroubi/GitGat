import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { closeMenu } from "../lib/menu";
import { MOCK_ROOT, failMock, mockCalls, resetMock } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { assets } from "../lib/stores/assets.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { locks } from "../lib/stores/locks.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Assets from "./Assets.svelte";
import Branches from "./Branches.svelte";
import Changes from "./Changes.svelte";

const items = () => [...document.querySelectorAll<HTMLElement>(".ctx .ctx-item")];
const nameOf = (e: Element) => e.querySelector("bdi")!.textContent;
const labels = () =>
  [...(document.querySelector(".ctx")?.children ?? [])].map((e) => (e.className === "ctx-sep" ? "—" : nameOf(e)));
const pick = (label: string) => fireEvent.click(items().find((e) => nameOf(e) === label)!);
const why = (label: string) => items().find((e) => nameOf(e) === label)?.querySelector(".ctx-why")?.textContent;
const writeText = vi.fn(async (_: string) => {});

beforeEach(async () => {
  writeText.mockClear();
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  resetMock();
  changes.filter = "";
  branches.reset();
  assets.reset();
  locks.reset();
  await repo.open(MOCK_ROOT);
  await changes.refresh();
  await repo.refreshHead();
});
afterEach(() => closeMenu(false));

describe("the menu of a changed file", () => {
  const row = (container: HTMLElement, key: string) =>
    container.querySelector<HTMLElement>(`[data-key="${key}"] [data-row-button]`)!;

  it("stages, discards after a question, and copies", async () => {
    const { container, getByText } = render(Changes);
    await waitFor(() => expect(getByText("Changes · 5")).toBeTruthy());
    const path = "Config/DefaultEngine.ini";
    await fireEvent.contextMenu(row(container, `unstaged:${path}`));
    expect(changes.selected).toEqual({ path, side: "unstaged" });
    expect(labels()).toEqual(["Stage", "Discard changes…", "—", "Open", "Show in Explorer", "File history", "—", "Copy path", "Copy full path"]);
    await pick("Discard changes…");
    await waitFor(() => expect(container.ownerDocument.querySelector("dialog[open]")).toBeTruthy());
    expect(mockCalls.filter((c) => c.command === "discard_paths")).toHaveLength(0);
    await fireEvent.contextMenu(row(container, `unstaged:${path}`));
    await pick("Copy full path");
    expect(writeText).toHaveBeenLastCalledWith(`${MOCK_ROOT}\\Config\\DefaultEngine.ini`);
    await fireEvent.contextMenu(row(container, `unstaged:${path}`));
    await pick("Stage");
    await waitFor(() => expect(getByText("Staged · 3")).toBeTruthy());
    await fireEvent.contextMenu(row(container, `staged:${path}`));
    expect(labels()).toEqual(["Unstage", "—", "Open", "Show in Explorer", "File history", "—", "Copy path", "Copy full path"]);
  });

  it("offers no Discard for a new file, and says why a locked one can't be staged", async () => {
    const { container, getByText } = render(Changes);
    await waitFor(() => expect(getByText("Changes · 5")).toBeTruthy());
    const fresh = changes.unstaged.find((e) => e.unstaged === "?")!;
    await fireEvent.contextMenu(row(container, `unstaged:${fresh.path}`));
    expect(fresh.path).toMatch(/\.md$/);
    expect(labels()).toEqual(["Stage", "Ignore", "—", "Open", "Show in Explorer", "—", "Copy path", "Copy full path"]);
    const theirs = changes.unstaged.find((e) => e.lockOwner)!;
    await fireEvent.contextMenu(row(container, `unstaged:${theirs.path}`));
    // Gate opens text and pictures only.
    expect(theirs.path).toMatch(/\.(uasset|umap)$/);
    expect(labels()).not.toContain("Open");
    await pick("Copy Unreal path");
    expect(writeText.mock.lastCall![0]).toMatch(/^\/Game\/[^.]+$/);
    await fireEvent.contextMenu(row(container, `unstaged:${theirs.path}`));
    expect(why("Stage")).toBe(`Locked by ${theirs.lockOwner!.name.split(" ")[0]}`);
  });

  it("opens a text file and shows it in Explorer, and says so when that fails", async () => {
    const { container, getByText } = render(Changes);
    await waitFor(() => expect(getByText("Changes · 5")).toBeTruthy());
    const path = "Config/DefaultEngine.ini";
    const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);
    await fireEvent.contextMenu(row(container, `unstaged:${path}`));
    await pick("Open");
    await waitFor(() => expect(sent("open_file")).toEqual([{ path }]));
    failMock("show_in_explorer", { kind: "file_gone", message: "The file isn't there any more." });
    await fireEvent.contextMenu(row(container, `unstaged:${path}`));
    await pick("Show in Explorer");
    await waitFor(() => expect(sent("show_in_explorer")).toEqual([{ path }]));
    await waitFor(() => expect(toasts.items.at(-1)?.message).toBe("The file isn't there any more."));
  });

  it("Ctrl+C on a row copies its path", async () => {
    const { container, getByText } = render(Changes);
    await waitFor(() => expect(getByText("Changes · 5")).toBeTruthy());
    const at = row(container, "unstaged:Config/DefaultEngine.ini");
    at.focus();
    await fireEvent.keyDown(at, { key: "c", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith("Config/DefaultEngine.ini");
  });
});

describe("the menu of an asset", () => {
  it("copies its names and goes to Changes only when it is changed", async () => {
    const { getByRole } = render(Assets);
    const grid = await waitFor(() => getByRole("treegrid", { name: "Protected files" }));
    assets.filter({ search: "Content/Materials" });
    const plain = await waitFor(() => {
      const found = [...grid.querySelectorAll<HTMLElement>('[data-path^="Content/"]')].find(
        (e) => !e.querySelector(".letter") && !e.hasAttribute("aria-expanded"),
      );
      expect(found).toBeTruthy();
      return found!;
    });
    await fireEvent.contextMenu(plain);
    expect(labels()).toEqual(["Show in Explorer", "File history", "—", "Copy path", "Copy full path", "Copy Unreal path"]);
    await pick("Copy Unreal path");
    expect(writeText.mock.lastCall![0]).toBe(
      `/Game/${plain.dataset.path!.replace(/^Content\//, "").replace(/\.[^.]+$/, "")}`,
    );
    plain.focus();
    await fireEvent.keyDown(plain, { key: "c", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith(plain.dataset.path);
    assets.filter({ search: "", changed: true });
    const edited = await waitFor(() => {
      const found = [...grid.querySelectorAll<HTMLElement>("[data-path]")].find((e) => e.querySelector(".letter"));
      expect(found).toBeTruthy();
      return found!;
    });
    const path = edited.dataset.path!;
    await fireEvent.contextMenu(edited);
    expect(labels()).toContain("Show in Changes");
    await pick("Show in Changes");
    expect(route.current).toBe("changes");
    expect(changes.selected?.path).toBe(path);
  });
});

describe("the menu of a branch", () => {
  const row = (container: HTMLElement, name: string) =>
    container.querySelector<HTMLElement>(`[data-branch="${name}"] [data-row-button]`)!;

  it("offers what fits the branch", async () => {
    const { container, getByText, getByRole } = render(Branches);
    await waitFor(() => expect(getByText("Local · 4")).toBeTruthy());
    await fireEvent.contextMenu(row(container, "feature/hero-level"));
    expect(labels()).toEqual(["Push", "Update from main…", "—", "Rename…", "Copy name"]);
    await fireEvent.contextMenu(row(container, "spike/lumen-settings"));
    expect(labels()).toEqual(["Switch", "Publish", "Bring into feature/hero-level…", "—", "Rename…", "Copy name", "—", "Delete…"]);
    await pick("Copy name");
    expect(writeText).toHaveBeenLastCalledWith("spike/lumen-settings");
    await fireEvent.contextMenu(row(container, "spike/lumen-settings"));
    await pick("Delete…");
    await waitFor(() => expect(getByRole("heading", { name: /Delete branch/ })).toBeTruthy());
    expect(mockCalls.filter((c) => c.command === "delete_branch")).toHaveLength(0);
  });

  it("a remote branch can be checked out and copied, not deleted", async () => {
    const { container, getByText } = render(Branches);
    await waitFor(() => expect(getByText("Local · 4")).toBeTruthy());
    const name = branches.untracked[0].name;
    await fireEvent.contextMenu(row(container, name));
    expect(labels()).toEqual(["Check out", "Bring into feature/hero-level…", "—", "Copy name"]);
    const at = row(container, name);
    at.focus();
    await fireEvent.keyDown(at, { key: "c", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith(name);
  });
});
