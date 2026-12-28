import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { forgetQuiet } from "../lib/components/NoIgnoreNotice.svelte";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, mockNoIgnore, resetMock } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Changes from "./Changes.svelte";
import RepoFiles from "./RepoFiles.svelte";

describe("An Unreal project without .gitignore", () => {
  beforeEach(async () => {
    resetMock();
    forgetQuiet();
    mockNoIgnore(4120);
    await repo.open(MOCK_ROOT);
  });

  it("is told quietly, and Create… opens the file to read first", async () => {
    const view = render(Changes);
    const note = await view.findByRole("note", { name: "No .gitignore" });
    expect(note.textContent!.replace(/\s+/g, " ")).toContain("so 4,120 generated files show as new.");
    await fireEvent.click(within(note).getByRole("button", { name: "Create…" }));
    expect(route.current).toBe("files");
    view.unmount();
    const files = render(RepoFiles);
    await waitFor(() => expect(files.container.querySelector("dialog.create[open]")).toBeTruthy());
  });

  it("stays quiet after Not now, also when the screen is opened again", async () => {
    const view = render(Changes);
    const note = await view.findByRole("note", { name: "No .gitignore" });
    await fireEvent.click(within(note).getByRole("button", { name: "Not now" }));
    expect(view.queryByRole("note", { name: "No .gitignore" })).toBeNull();
    view.unmount();
    const again = render(Changes);
    await new Promise((r) => setTimeout(r, 20));
    expect(again.queryByRole("note", { name: "No .gitignore" })).toBeNull();
  });
});

describe("A repository file that Git can't read", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_TOOLS_ROOT);
  });

  it("is saved as UTF-8 or renamed, and Undo takes it back", async () => {
    const view = render(RepoFiles);
    await fireEvent.click(await view.findByRole("button", { name: "Save .gitignore as UTF-8" }));
    await view.findByText(/Saved \.gitignore as UTF-8\./);
    expect(view.queryByRole("button", { name: "Save .gitignore as UTF-8" })).toBeNull();
    await fireEvent.click(view.getByRole("button", { name: "Undo" }));
    await view.findByRole("button", { name: "Save .gitignore as UTF-8" });
    await fireEvent.click(view.getByRole("button", { name: "Rename .gitattributes.txt to .gitattributes" }));
    await view.findByText(/Renamed \.gitattributes\.txt to \.gitattributes\./);
  });
});
