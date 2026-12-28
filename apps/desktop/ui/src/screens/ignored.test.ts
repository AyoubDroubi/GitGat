import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, answerMock, mockCalls, mockIgnored, resetMock } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { ignored } from "../lib/stores/ignored.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Changes from "./Changes.svelte";
import RepoFiles from "./RepoFiles.svelte";

const list = {
  rows: [
    { path: "Content/Saved/BP_Door.uasset", example: "Content/Saved/BP_Door.uasset", files: 1 },
    { path: "Saved/", example: "Saved/Logs/a.log", files: 4120 },
  ],
  rowCount: 2,
  files: 4121,
  assets: 1,
};

describe("Ignored files", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    ignored.hide();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    await changes.refresh();
    mockIgnored(list);
    mockCalls.length = 0;
  });

  it("are looked for only when a person asks, and say which rule hides them", async () => {
    const view = render(Changes);
    await waitFor(() => expect(view.getByLabelText("Filter files")).toBeTruthy());
    expect(mockCalls.some((c) => c.command === "ignored_files")).toBe(false);
    await fireEvent.input(view.getByLabelText("Filter files"), { target: { value: "bp_door.uasset-no" } });
    await fireEvent.click(await view.findByRole("button", { name: "Look in the ignored files too" }));
    await fireEvent.input(view.getByLabelText("Filter files"), { target: { value: "" } });
    await waitFor(() => expect(view.getByText("Ignored · 4,121")).toBeTruthy());
    expect(view.getByText("4,120 files")).toBeTruthy();

    const give = answerMock("why_ignored");
    await fireEvent.click(view.getByRole("button", { name: "Why is Content/Saved/BP_Door.uasset ignored?" }));
    await waitFor(() => expect(mockCalls.find((c) => c.command === "why_ignored")?.args).toMatchObject({ path: "Content/Saved/BP_Door.uasset" }));
    give({ rule: { source: ".gitignore", line: 12, pattern: "Saved/", ignores: true }, tracked: false });
    const dialog = within(document.querySelector("dialog[aria-labelledby=why-title]") as HTMLElement);
    await waitFor(() => expect(dialog.getByText(/It hides every folder with this name/)).toBeTruthy());
    expect(dialog.getByRole("button", { name: "Open .gitignore" })).toBeTruthy();
    await fireEvent.click(dialog.getByRole("button", { name: "Close" }));

    await fireEvent.click(view.getByRole("button", { name: "Hide the ignored files" }));
    expect(view.queryByText("Ignored · 4,121")).toBeNull();
  });

  it("are named in Repository files when they are assets in Content", async () => {
    const { createRepoFile } = await import("../lib/api");
    await createRepoFile("gitignore", "Saved/\n");
    const view = render(RepoFiles);
    await waitFor(() => expect(view.getByText(/1 asset in Content is ignored/)).toBeTruthy());
    await fireEvent.click(view.getByRole("button", { name: "Show ignored files" }));
    expect(route.current).toBe("changes");
    expect(ignored.shown).toBe(true);
  });
});
