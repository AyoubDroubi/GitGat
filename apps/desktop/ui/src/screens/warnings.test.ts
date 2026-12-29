import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { failMock, MOCK_ROOT, mockAddFile, mockCalls, mockWarnings, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Changes from "./Changes.svelte";

const LOG = "Saved/Logs/Hero.log";
const text = (el: Element) => el.textContent!.replace(/\s+/g, " ").trim();
const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);

describe("Before a commit that will hurt later", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    mockAddFile(LOG);
    mockAddFile("Hero.psd");
    mockAddFile("notes.ini");
    await changes.refresh();
  });

  it("names a large file, and takes it out of the commit", async () => {
    mockWarnings([{ kind: "large", path: "Hero.psd", bytes: 188_743_680 }]);
    const view = render(Changes);
    await changes.stage(["Hero.psd"]);
    const note = await waitFor(() => view.getByRole("note", { name: "Before you commit Hero.psd" }));
    expect(text(note)).toContain("and not in Git LFS. It stays in the history for good.");
    await fireEvent.click(within(note).getByRole("button", { name: "Unstage" }));
    await waitFor(() => expect(view.queryByRole("note", { name: "Before you commit Hero.psd" })).toBeNull());
  });

  it("says when it could not look, until a look worked", async () => {
    const view = render(Changes);
    failMock("staged_secrets", { kind: "io", message: "the disk is gone" });
    await changes.stage(["notes.ini"]);
    const note = await waitFor(() => view.getByRole("note", { name: "Not checked" }));
    expect(text(note)).toContain("The check for passwords could not run.");
    await fireEvent.click(within(note).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(view.queryByRole("note", { name: "Not checked" })).toBeNull());
  });

  it("shows the file with conflict signs, and never blocks the commit", async () => {
    mockWarnings([{ kind: "conflictSigns", path: "notes.ini", line: 4 }]);
    const view = render(Changes);
    await changes.stage(["notes.ini"]);
    const note = await waitFor(() => view.getByRole("note", { name: "Before you commit notes.ini" }));
    expect(text(note)).toContain("still holds conflict signs, from line 4 on.");
    await fireEvent.click(within(note).getByRole("button", { name: "Show" }));
    expect(changes.selected).toMatchObject({ path: "notes.ini", side: "staged" });
    await fireEvent.input(view.getByLabelText("Summary"), { target: { value: "fix: notes" } });
    expect((view.getByRole("button", { name: /^Commit/ }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("says when only the line endings changed, and never blocks the commit", async () => {
    mockWarnings([{ kind: "lineEndings", path: "notes.ini" }]);
    const view = render(Changes);
    await changes.stage(["notes.ini"]);
    const note = await waitFor(() => view.getByRole("note", { name: "Before you commit notes.ini" }));
    expect(text(note)).toContain("notes.ini: every changed line differs only in its line ending.");
    await fireEvent.input(view.getByLabelText("Summary"), { target: { value: "fix: notes" } });
    expect((view.getByRole("button", { name: /^Commit/ }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("says which types a change of the rules leaves without protection", async () => {
    mockAddFile(".gitattributes");
    await changes.refresh();
    mockWarnings([{ kind: "unprotected", path: ".gitattributes", types: [".uasset", ".umap"], files: 1204 }]);
    const view = render(Changes);
    await changes.stage([".gitattributes"]);
    const note = await waitFor(() => view.getByRole("note", { name: "Fewer files are protected" }));
    expect(text(note)).toContain(
      "This commit changes the rules: .uasset and .umap are no longer protected (1,204 files).",
    );
    expect(view.queryByRole("note", { name: /^Before you commit/ })).toBeNull();
    await fireEvent.click(within(note).getByRole("button", { name: "Show" }));
    expect(changes.selected).toMatchObject({ path: ".gitattributes", side: "staged" });
  });

  it("ignores the folders of Unreal, and Undo takes only the rule back", async () => {
    mockWarnings([{ kind: "unrealFolder", path: "Saved/", files: 1 }]);
    const view = render(Changes);
    await changes.stage([LOG]);
    const note = await waitFor(() => view.getByRole("note", { name: "Folders that Unreal makes itself" }));
    expect(text(note)).toContain("Unreal makes Saved/ itself. 1 file of them is staged.");
    await fireEvent.click(within(note).getByRole("button", { name: "Ignore them" }));
    await waitFor(() => expect(sent("ignore_folders")).toEqual([expect.objectContaining({ folders: ["Saved/"] })]));
    await waitFor(() => expect(toasts.items.at(-1)?.message).toBe("Added /Saved/ to .gitignore."));
    toasts.items.at(-1)!.action!.run();
    await waitFor(() => expect(changes.unstaged.some((e) => e.path === LOG)).toBe(true));
    expect(sent("undo_ignore")).toEqual([expect.objectContaining({ added: "/Saved/\n", onlyHere: false })]);
  });

  it("says that a part of a level stays behind, and stages it or leaves it", async () => {
    const actor = (n: number) => `Content/__ExternalActors__/Maps/L_Town/A/B${n}/X${n}.uasset`;
    const named = { name: "Part of L_Town" };
    mockAddFile("Content/Maps/L_Town.umap");
    mockAddFile(actor(1));
    mockAddFile(actor(2));
    await changes.refresh();
    const view = render(Changes);
    expect(view.queryByRole("note", named)).toBeNull();
    await changes.stage(["Content/Maps/L_Town.umap"]);
    const note = await view.findByRole("note", named);
    expect(text(note)).toContain("2 more files of L_Town are not staged.");
    await fireEvent.click(within(note).getByRole("button", { name: "Stage them" }));
    await waitFor(() => expect(view.queryByRole("note", named)).toBeNull());
    await changes.unstage([actor(2)]);
    await fireEvent.click(within(await view.findByRole("note", named)).getByRole("button", { name: "Leave out" }));
    expect(view.queryByRole("note", named)).toBeNull();
  });
});
