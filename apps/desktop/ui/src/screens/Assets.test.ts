import { fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  MOCK_ROOT,
  MOCK_TOOLS_ROOT,
  failMock,
  holdMock,
  mockAssetsCase,
  mockCalls,
  mockRealLocks,
  resetMock,
} from "../lib/mock";
import { assets } from "../lib/stores/assets.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { locks } from "../lib/stores/locks.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Assets from "./Assets.svelte";

/** `real`: exactly what the Rust backend sends today, without the lock design. */
async function openAt(path: string, real = true) {
  await repo.open(path);
  if (real) mockRealLocks();
  await changes.refresh();
}

async function shown() {
  const view = render(Assets);
  const grid = await waitFor(() => view.getByRole("treegrid", { name: "Protected files" }));
  const rows = () => within(grid).getAllByRole("row");
  const row = (path: string) => grid.querySelector<HTMLElement>(`[data-path="${path}"]`);
  const search = view.getByRole("textbox", { name: "Search by name or folder" }) as HTMLInputElement;
  const find = async (text: string) => {
    await fireEvent.input(search, { target: { value: text } });
    await waitFor(() => expect(assets.head?.matches).not.toBe(assets.summary?.total));
  };
  return { ...view, grid, rows, row, search, find };
}

describe("Assets screen", () => {
  beforeEach(() => {
    resetMock();
    locks.reset();
    assets.reset();
  });

  it("sorts by a header, then the other way round, then folder by folder again", async () => {
    await openAt(MOCK_ROOT);
    const view = await shown();
    const asked = () => mockCalls.filter((c) => c.command === "assets_page").at(-1)?.args?.query;
    const button = (name: RegExp) => screen.getByRole("button", { name });
    await fireEvent.click(button(/^Sort by size$/));
    await waitFor(() => expect(asked()).toMatchObject({ sort: "size", descending: false }));
    expect(button(/^Sort by size, ascending$/).getAttribute("aria-pressed")).toBe("true");
    await fireEvent.click(button(/^Sort by size/));
    await waitFor(() => expect(asked()).toMatchObject({ sort: "size", descending: true }));
    await fireEvent.click(button(/^Sort by size, descending$/));
    await waitFor(() => expect(asked()).toMatchObject({ sort: "path", descending: false }));
    expect(view.rows().length).toBeGreaterThan(0);
  });

  it("lists protected files nobody has changed, in a window of rows", async () => {
    await openAt(MOCK_ROOT);
    const { rows, find, row, grid, container } = await shown();
    expect(rows().length).toBeLessThan(60);
    expect(Number(grid.getAttribute("aria-rowcount"))).toBeGreaterThan(2_000);
    await waitFor(() => expect(container.textContent).toContain("*.umap"));
    expect(container.textContent).toContain("origin/main");

    await find("M_Water");
    const water = await waitFor(() => row("Content/Materials/M_Water.uasset")!);
    expect(water.textContent).toContain("M_Water.uasset");
    expect(water.textContent).toContain("Content/Materials/");
    expect(water.textContent).toContain("Material");
    expect(water.textContent).toMatch(/\d (KB|MB)/);
    expect(water.textContent).not.toContain("Modified");
  });

  it("without Barrage Keeper it says so once and has no lock buttons", async () => {
    await openAt(MOCK_ROOT);
    const { getAllByText, queryByRole, queryAllByRole } = await shown();
    expect(getAllByText(/Not linked to Barrage Keeper/)).toHaveLength(1);
    expect(queryAllByRole("button", { name: /lock/i })).toEqual([]);
    expect(queryByRole("group", { name: "Filter by lock" })).toBeNull();
  });

  it("'Changed by me' leaves the changed files, with what changed", async () => {
    await openAt(MOCK_ROOT);
    const { getByRole, rows, row } = await shown();
    const toggle = getByRole("button", { name: /Changed by me/ });
    expect(toggle.textContent).toContain("4");
    await fireEvent.click(toggle);
    await waitFor(() =>
      expect(rows().map((r) => r.dataset.path)).toEqual([
        "Content/Blueprints/AI/BP_Enemy_Archer.uasset",
        "Content/Blueprints/BP_HeroDoor.uasset",
        "Content/Maps/L_HeroLevel.umap",
        "Content/Materials/M_Stone.uasset",
      ]),
    );
    expect(toggle.getAttribute("aria-pressed")).toBe("true");
    const door = row("Content/Blueprints/BP_HeroDoor.uasset")!;
    expect(door.textContent).toContain("New");
    expect(door.textContent).toMatch(/Added\s*, staged/);
    expect(row("Content/Materials/M_Stone.uasset")!.textContent).toMatch(/Modified\s*, not staged/);
  });

  it("follows a change of the working tree", async () => {
    await openAt(MOCK_ROOT);
    const { getByRole } = await shown();
    await changes.stage(["Content/Materials/M_Stone.uasset"]);
    await changes.commit("done");
    await waitFor(() => expect(getByRole("button", { name: /Changed by me/ }).textContent).toContain("1"));
  });

  it("filters by kind and folder, with counts, and clears them", async () => {
    await openAt(MOCK_ROOT);
    const { getByRole, container, findByRole, queryByRole } = await shown();
    const filters = getByRole("complementary", { name: "Filters" });
    const sounds = filters.querySelector<HTMLElement>('[data-kind="sound"]')!;
    expect(sounds.textContent).toMatch(/Sounds\s*360/);
    await fireEvent.click(sounds);
    await waitFor(() => expect(getByRole("status", { name: "Matching files" }).textContent).toContain("360 files"));
    // Other kinds keep their counts, so one can move from one to another.
    expect(filters.querySelector('[data-kind="mesh"]')).not.toBeNull();

    await fireEvent.click(filters.querySelector<HTMLElement>('[data-folder="Content"]')!);
    await waitFor(() => expect(filters.querySelector('[data-folder="Audio"]')).not.toBeNull());
    await fireEvent.click(filters.querySelector<HTMLElement>('[data-folder="Audio"]')!);
    await findByRole("button", { name: "Up to Content" });
    expect(container.querySelector('[data-folder="Wind"]')).not.toBeNull();

    await fireEvent.click(getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(assets.head?.matches).toBe(assets.summary?.total));
    expect(queryByRole("button", { name: "Clear filters" })).toBeNull();
  });

  it("folds the actors of a level and opens them by mouse", async () => {
    await openAt(MOCK_ROOT);
    const { find, row, rows, getByRole } = await shown();
    await find("L_HeroLevel");
    const level = await waitFor(() => {
      expect(rows()).toHaveLength(1);
      return row("Content/Maps/L_HeroLevel.umap")!;
    });
    expect(level.getAttribute("aria-expanded")).toBe("false");
    expect(level.textContent).toContain("640 actors");
    await fireEvent.click(getByRole("button", { name: "Show the actors of L_HeroLevel.umap" }));
    await waitFor(() => expect(rows().length).toBeGreaterThan(10));
    expect(rows()[1].getAttribute("aria-level")).toBe("2");
    expect(row("Content/Maps/L_HeroLevel.umap")!.getAttribute("aria-expanded")).toBe("true");
  });

  it("shows actors whose level is not in the list as their own group", async () => {
    await openAt(MOCK_ROOT);
    const { find, rows } = await shown();
    await find("L_Arena");
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(rows()[0].textContent).toMatch(/Actors of\s+L_Arena\.umap/);
    const writeText = vi.fn(async (_: string) => {});
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    await fireEvent.keyDown(rows()[0], { key: "c", ctrlKey: true });
    expect(writeText.mock.calls.flat().join()).toMatch(/L_Arena\.umap$/);
    expect(rows()[0].textContent).toContain("75 actors");
  });

  it("is driven by the keyboard: search, rows, open and fold", async () => {
    await openAt(MOCK_ROOT);
    const { find, search, rows, grid } = await shown();
    const active = () => document.activeElement as HTMLElement;
    await fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    expect(active()).toBe(search);
    await find("L_HeroLevel");
    await waitFor(() => expect(rows()).toHaveLength(1));
    await fireEvent.keyDown(search, { key: "ArrowDown" });
    await waitFor(() => expect(active().dataset.index).toBe("0"));
    await fireEvent.keyDown(active(), { key: "ArrowRight" });
    await waitFor(() => expect(rows().length).toBeGreaterThan(10));
    await fireEvent.keyDown(active(), { key: "ArrowDown" });
    await fireEvent.keyDown(active(), { key: "ArrowDown" });
    await waitFor(() => expect(active().dataset.index).toBe("2"));
    // One tab stop in the whole grid.
    expect(grid.querySelectorAll('[role="row"][tabindex="0"]')).toHaveLength(1);
    await fireEvent.keyDown(active(), { key: "ArrowLeft" });
    await waitFor(() => expect(active().dataset.index).toBe("0"));
    await fireEvent.keyDown(active(), { key: "End" });
    await waitFor(() => expect(active().dataset.index).toBe("640"));
    await fireEvent.keyDown(active(), { key: "Home" });
    await waitFor(() => expect(active().dataset.index).toBe("0"));
    await fireEvent.keyDown(active(), { key: "ArrowLeft" });
    await waitFor(() => expect(rows()).toHaveLength(1));
    await fireEvent.keyDown(search, { key: "Escape" });
    await waitFor(() => expect(search.value).toBe(""));
  });

  it("the search is emptied with its button, which keeps the keyboard in the field", async () => {
    await openAt(MOCK_ROOT);
    const { search, findByRole, queryByRole } = await shown();
    expect(queryByRole("button", { name: "Clear the search" })).toBeNull();
    await fireEvent.input(search, { target: { value: "hero" } });
    await fireEvent.click(await findByRole("button", { name: "Clear the search" }));
    expect(search.value).toBe("");
    expect(document.activeElement).toBe(search);
  });

  it("says when no file matches the filters", async () => {
    await openAt(MOCK_ROOT);
    const { search, findByText } = await shown();
    await fireEvent.input(search, { target: { value: "no such file" } });
    await findByText("No protected file matches the filters.");
  });

  it("shows that it is listing until the first answer", async () => {
    await openAt(MOCK_ROOT);
    const release = holdMock("load_assets");
    const { getByText, findByRole } = render(Assets);
    const loading = getByText("Listing protected files…").closest("[role=status]")!;
    expect(loading.getAttribute("aria-busy")).toBe("true");
    release();
    await findByRole("treegrid");
  });

  it("a failed listing shows the reason and no list, and can be tried again", async () => {
    await openAt(MOCK_ROOT);
    mockAssetsCase("overridden");
    const { findByRole, getByRole, queryByRole, container } = render(Assets);
    const alert = await findByRole("alert");
    expect(alert.textContent).toContain("Protected-file rules unavailable: .git/info/attributes may override");
    expect(queryByRole("treegrid")).toBeNull();
    expect(container.textContent).not.toContain("protects nothing");
    mockAssetsCase(null);
    await fireEvent.click(getByRole("button", { name: "Try again" }));
    await findByRole("treegrid");
    expect(queryByRole("alert")).toBeNull();
  });

  it("shows the message of an error kind it does not know", async () => {
    await openAt(MOCK_ROOT);
    failMock("load_assets", { kind: "kind_from_the_future", message: "SHA-256 repositories are not supported" });
    const { findByRole } = render(Assets);
    expect((await findByRole("alert")).textContent).toContain("SHA-256 repositories are not supported");
  });

  it("without a default branch it offers to detect it", async () => {
    await openAt(MOCK_TOOLS_ROOT);
    const { findByRole, getByRole, queryByRole, findByText } = render(Assets);
    await findByRole("status", { name: "Protected-file rules" });
    expect(queryByRole("alert")).toBeNull();
    await fireEvent.click(getByRole("button", { name: "Detect default branch" }));
    await findByText("No file matches the rules yet");
  });

  it("shows the warning of the status when only that one can't tell", async () => {
    await openAt(MOCK_ROOT);
    changes.accept({
      ...changes.view!,
      lockability: { state: "unavailable", kind: "attributes_overridden", message: "info/attributes overrides" },
    });
    const { getByRole } = render(Assets);
    expect(getByRole("alert").textContent).toContain("Protected-file rules unavailable: info/attributes overrides");
  });

  it("a repository that protects nothing gets the lines to copy, and nothing is written", async () => {
    await openAt(MOCK_ROOT);
    mockAssetsCase("nothing");
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    try {
      const { findByText, findByRole, getByLabelText } = render(Assets);
      await findByText("This repository protects nothing yet");
      expect(getByLabelText("Lines for .gitattributes").textContent).toContain("*.uasset filter=lfs");
      await fireEvent.click(await findByRole("button", { name: "Copy lines" }));
      await findByRole("button", { name: "Copied" });
      expect(writeText).toHaveBeenCalledWith(
        "*.uasset filter=lfs diff=lfs merge=lfs -text lockable\n*.umap filter=lfs diff=lfs merge=lfs -text lockable\n",
      );
    } finally {
      vi.unstubAllGlobals();
    }
    const read = ["open_repo", "head", "get_status", "load_assets", "assets_page", "lock_rules", "file_diff", "staged_secrets", "staged_warnings"];
    expect(mockCalls.map((c) => c.command).filter((c) => !read.includes(c) && !/recent|setting|branch|history/.test(c))).toEqual([]);
  });

  it("tells rules that match no file from no rules at all", async () => {
    await openAt(MOCK_ROOT);
    mockAssetsCase("nomatch");
    const { findByText, queryByText } = render(Assets);
    await findByText("No file matches the rules yet");
    expect(queryByText("This repository protects nothing yet")).toBeNull();
  });

  it("warns about names it can't use, beside the list", async () => {
    await openAt(MOCK_ROOT);
    mockAssetsCase("unlisted");
    const { getByRole } = await shown();
    const warning = getByRole("status", { name: "Files that can't be checked" });
    expect(warning.textContent).toContain("2 files have names Barrage Gate can't use");
    expect(warning.textContent).toContain("Content/Old/caf\\xE9.uasset");
  });

  it("says when rows of the list can't be read", async () => {
    await openAt(MOCK_ROOT);
    const { search, findByRole, queryByRole, getByRole } = await shown();
    failMock("assets_page", { kind: "internal", message: "worker stopped" });
    await fireEvent.input(search, { target: { value: "door" } });
    const said = (await findByRole("alert")).textContent;
    expect(said).toContain("Barrage Gate ran into an error of its own");
    expect(said).not.toContain("worker stopped");
    await fireEvent.click(getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(queryByRole("alert")).toBeNull());
  });

  it("the lock design of the fixture: states, filter, and actions that wait for Barrage Keeper", async () => {
    await openAt(MOCK_ROOT, false);
    const { findByRole, rows, row, getByRole, queryByText } = await shown();
    const tabs = await findByRole("group", { name: "Filter by lock" });
    expect(queryByText(/Not linked to Barrage Keeper/)).toBeNull();
    await fireEvent.click(within(tabs).getByRole("button", { name: /Teammates\s*3/ }));
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(row("Content/Maps/L_Forest.umap")!.textContent).toContain("Sara Haddad");
    expect(row("Content/Materials/M_Water.uasset")!.textContent).toContain("held too long");
    const force = getByRole("button", { name: "Force unlock M_Water.uasset" }) as HTMLButtonElement;
    expect([force.disabled, force.title]).toEqual([true, "Coming with Barrage Keeper"]);
    await fireEvent.click(within(tabs).getByRole("button", { name: /Mine\s*2/ }));
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect((getByRole("button", { name: "Unlock BP_HeroDoor.uasset" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("asks to open a repository when none is open", () => {
    repo.close();
    const { getByRole } = render(Assets);
    expect(getByRole("button", { name: "Open folder…" })).toBeTruthy();
  });
});
