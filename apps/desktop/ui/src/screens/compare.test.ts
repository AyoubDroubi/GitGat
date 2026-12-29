import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, failMock, holdMock, mockCalls, mockEngines, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Changes from "./Changes.svelte";
import History from "./History.svelte";
import Settings from "./Settings.svelte";

const NAME = "Compare in Unreal Editor";
const HINT = "Binary content can't be shown or merged line by line.";
const checks = () => mockCalls.filter((c) => c.command === "compare_check").map((c) => c.args.target);

beforeEach(async () => {
  resetMock();
  await repo.open(MOCK_ROOT);
  await changes.refresh();
  mockCalls.length = 0;
});

describe("Compare in the screens", () => {
  it("is offered for an asset that was changed", async () => {
    const view = render(Changes);
    const path = "Content/Materials/M_Stone.uasset";
    changes.select({ path: path, side: "unstaged" });
    await waitFor(() => expect(view.getByRole("button", { name: NAME })).toBeTruthy());
    await waitFor(() => expect(checks()).toEqual([{ type: "unstaged", path }]));
    expect(view.queryByText(HINT)).toBeNull();
  });

  it("says of a new asset that there is one version", async () => {
    const view = render(Changes);
    changes.select({ path: "Content/Blueprints/BP_HeroDoor.uasset", side: "staged" });
    await waitFor(() =>
      expect(view.getByText("There is only one version, so there is nothing to compare.")).toBeTruthy(),
    );
    expect(view.queryByRole("button", { name: NAME })).toBeNull();
    expect(checks()).toEqual([]);
  });

  it("can compare a new name with the old one", async () => {
    const path = "Content/Blueprints/BP_HeroDoor.uasset";
    const old = "Content/Blueprints/BP_Door.uasset";
    const view = render(Changes);
    const entry = changes.view!.entries.find((e) => e.path === path)!;
    entry.renamedFrom = old;
    changes.view = { ...changes.view!, entries: [...changes.view!.entries] };
    changes.select({ path: path, side: "staged" });
    await waitFor(() => expect(view.getByRole("button", { name: NAME })).toBeTruthy());
    expect(view.container.querySelector(".sizes")!.textContent).toMatch(/Renamed from\s+Content\/Blueprints\/BP_Door\.uasset\s+· /);
  });

  it("is not offered for a map", async () => {
    const map = changes.view!.entries.find((e) => e.path.endsWith(".umap"))!;
    const view = render(Changes);
    changes.select({ path: map.path, side: map.unstaged ? "unstaged" : "staged" });
    await waitFor(() => expect(view.getByText(HINT)).toBeTruthy());
    expect(view.queryByRole("button", { name: NAME })).toBeNull();
  });

  it("compares the versions of a commit", async () => {
    const view = render(History);
    await waitFor(() => expect(history.rows.length).toBeGreaterThan(0));
    const at = history.rows.findIndex((c) => c.summary.startsWith("Merge PR 142"));
    const merge = history.rows[at];
    history.select(at);
    const path = "Content/Blueprints/AI/BP_Enemy_Archer.uasset";
    await history.selectFile(path);
    await waitFor(() => expect(view.getByRole("button", { name: NAME })).toBeTruthy());
    await waitFor(() => expect(checks()).toEqual([{ type: "commit", id: merge.id, path }]));
  });
});

describe("Unreal Editor in the settings", () => {
  it("lists what was found, with its folder", async () => {
    const release = holdMock("unreal_engines");
    const view = render(Settings);
    const item = view.getByText("Unreal Editor").parentElement!;
    expect(item.textContent).toContain("Checking…");
    release();
    await waitFor(() => expect(item.textContent).toContain("5.7.4"));
    expect(item.textContent).toContain("D:\\UE_5.7");
    expect(item.textContent).toContain("Compare uses the version each project asks for.");
    expect(item.textContent).toContain("Saved on this computer only. A repository can't change it.");
  });

  it("says when none was found, and takes a folder", async () => {
    mockEngines([]);
    const view = render(Settings);
    await waitFor(() => expect(view.getByText("No Unreal Engine was found on this computer.")).toBeTruthy());
    await fireEvent.click(view.getByRole("button", { name: "Add engine folder…" }));
    await waitFor(() => expect(view.queryByText("No Unreal Engine was found on this computer.")).toBeNull());
    expect(mockCalls.filter((c) => c.command === "add_engine_folder")).toHaveLength(1);
  });

  it("takes out only a folder that the person added", async () => {
    mockEngines([
      { version: "5.7.4", folder: "D:\\UE_5.7", added: false },
      { version: "5.6.1", folder: "D:\\My UE", added: true },
    ]);
    const view = render(Settings);
    await waitFor(() => expect(view.getByText("5.6.1")).toBeTruthy());
    expect(view.queryByRole("button", { name: "Remove D:\\UE_5.7" })).toBeNull();
    await fireEvent.click(view.getByRole("button", { name: "Remove D:\\My UE" }));
    await waitFor(() => expect(view.queryByText("5.6.1")).toBeNull());
    expect(view.getByText("5.7.4")).toBeTruthy();
    expect(mockCalls.at(-1)).toMatchObject({ command: "remove_engine_folder", args: { folder: "D:\\My UE" } });
  });

  it("refuses a folder without an editor, and keeps the list", async () => {
    const view = render(Settings);
    await waitFor(() => expect(view.getByText("5.7.4")).toBeTruthy());
    failMock("add_engine_folder", { kind: "not_an_engine", message: "" });
    await fireEvent.click(view.getByRole("button", { name: "Add engine folder…" }));
    await waitFor(() => expect(view.getByText("This folder doesn't contain Unreal Editor.")).toBeTruthy());
    expect(view.getByText("5.7.4")).toBeTruthy();
  });
});
