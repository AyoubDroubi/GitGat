import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, mockCalls, mockIgnored, resetMock } from "../lib/mock";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import RepoFiles from "./RepoFiles.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command);
const dialog = (title: string) => within(document.querySelector(`dialog[aria-labelledby=${title}]`) as HTMLElement);

describe("Repository files, beside other copies", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    await repo.loadRecents();
    mockCalls.length = 0;
  });

  it("names ignored files that a teammate would miss", async () => {
    mockIgnored({
      rows: [
        { path: "Content/Saved/BP_Door.uasset", example: "Content/Saved/BP_Door.uasset", files: 1 },
        { path: "Plugins/WaterFX/Binaries/", example: "Plugins/WaterFX/Binaries/Win64/a.dll", files: 14 },
      ],
      rowCount: 2,
      files: 15,
      assets: 1,
    });
    const view = render(RepoFiles);
    await fireEvent.click(await view.findByRole("button", { name: "What would a fresh copy lack?" }));
    await waitFor(() => expect(dialog("fresh-title").getByText("Content/Saved/BP_Door.uasset")).toBeTruthy());
    expect(dialog("fresh-title").getByText(/Ignored by line 12 of/)).toBeTruthy();
    expect(dialog("fresh-title").getByText("14 files. Needed by people without Visual Studio")).toBeTruthy();
  });

  it("says so when nothing is missing", async () => {
    const view = render(RepoFiles);
    await fireEvent.click(await view.findByRole("button", { name: "What would a fresh copy lack?" }));
    await waitFor(() => expect(dialog("fresh-title").getByText(/Nothing that Gate knows of/)).toBeTruthy());
  });

  it("copies the rules of another repository after showing them, with Undo", async () => {
    const view = render(RepoFiles);
    await fireEvent.click(await view.findByRole("button", { name: "Copy rules…" }));
    await waitFor(() => expect(dialog("copy-title").getByText("/Game/.vs/")).toBeTruthy());
    expect(sent("copy_rules")).toEqual([]);
    await fireEvent.click(dialog("copy-title").getByRole("button", { name: "Add 2 rules" }));
    await waitFor(() => expect(view.getByText(/Added 2 rules from another repository\./)).toBeTruthy());
    await fireEvent.click(view.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(sent("undo_copy_rules")).toHaveLength(1));
    expect(sent("undo_copy_rules")[0].args).toMatchObject({ copied: { ignore: { text: "/Game/.vs/\n" } } });
  });
});
