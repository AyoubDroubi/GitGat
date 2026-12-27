import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, failMock, holdMock, mockCalls, resetMock } from "../lib/mock";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import RepoFiles from "./RepoFiles.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command);

async function screen() {
  const view = render(RepoFiles);
  await waitFor(() => expect(view.getByText(".gitignore")).toBeTruthy());
  return view;
}

const row = (view: Awaited<ReturnType<typeof screen>>, name: string) =>
  within(view.getByText(name, { selector: "section li bdi" }).closest("li") as HTMLElement);

async function openCreate(name = ".gitignore") {
  const view = await screen();
  await fireEvent.click(row(view, name).getByRole("button", { name: `Create ${name}` }));
  const dialog = within(view.container.querySelector("dialog.create") as HTMLElement);
  const text = () => dialog.getByLabelText("Text of the file") as HTMLTextAreaElement;
  await waitFor(() => expect(text().value).not.toBe(""));
  return { view, dialog, text };
}

describe("Repository files", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    mockCalls.length = 0;
  });

  it("says of each file whether it is there", async () => {
    const view = await screen();
    expect(row(view, ".gitignore").getByText(/^Missing/)).toBeTruthy();
    expect(row(view, "README.md").getByText("Found.")).toBeTruthy();
    expect(row(view, "README.md").queryByRole("button")).toBeNull();
    expect(view.getByText(/not needed/).textContent).toContain(".mailmap");
  });

  it("names a file that Git can't read as what it is, and offers no second one", async () => {
    await repo.open(MOCK_TOOLS_ROOT);
    const view = await screen();
    expect(row(view, ".gitignore").getByText(/UTF-16/)).toBeTruthy();
    expect(row(view, ".gitignore").queryByRole("button")).toBeNull();
    expect(row(view, ".gitattributes").getByText(/\.gitattributes\.txt/)).toBeTruthy();
  });

  it("warns only about a missing file that most repositories need", async () => {
    const view = await screen();
    const warns = (name: string) => row(view, name).getByText(name).closest("li")!.querySelector(".state.look") !== null;
    expect([".gitignore", ".editorconfig"].map(warns)).toEqual([true, true]);
    expect(["README.md", "LICENSE", "CONTRIBUTING.md", "CODEOWNERS"].map(warns)).toEqual([false, false, false, false]);
  });

  it("never offers a licence by itself", async () => {
    const view = await screen();
    expect(row(view, "LICENSE").getByText(/normally has none/)).toBeTruthy();
    expect(row(view, "LICENSE").queryByRole("button")).toBeNull();
  });

  it("shows the whole text and what it hides, and writes nothing before Create", async () => {
    const { dialog, text } = await openCreate();
    expect(text().value).toContain("/Game/Saved/");
    await waitFor(() => expect(dialog.getByText(/Hides 3 new files/)).toBeTruthy());
    expect(sent("create_repo_file")).toEqual([]);
  });

  it("writes the text as the person left it", async () => {
    const { view, dialog, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "/mine/\n" } });
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(row(view, ".gitignore").getByText(/Found/)).toBeTruthy());
    expect(sent("create_repo_file")[0].args).toEqual({ id: "gitignore", text: "/mine/\n" });
    expect(sent("stage_paths").length + sent("commit").length).toBe(0);
  });

  it("asks before another suggestion replaces an edited text", async () => {
    const { dialog, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "/mine/\n" } });
    await fireEvent.click(dialog.getByRole("radio", { name: "Rust" }));
    expect(text().value).toBe("/mine/\n");
    await fireEvent.click(dialog.getByRole("button", { name: "Replace my text" }));
    await waitFor(() => expect(text().value).toContain("target/"));
  });

  it("takes a created file back with Undo", async () => {
    const { view, dialog } = await openCreate();
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(row(view, ".gitignore").getByText(/Found/)).toBeTruthy());
    await fireEvent.click(view.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(view.queryByText(/It is not committed/)).toBeNull());
    await waitFor(() => expect(row(view, ".gitignore").getByText(/^Missing/)).toBeTruthy());
  });

  it("keeps the text when the file could not be written", async () => {
    const { dialog, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "/mine/\n" } });
    failMock("create_repo_file", { kind: "invalid_input", message: "the file already exists" });
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(dialog.getByRole("alert").textContent).toContain("already exists"));
    expect(text().value).toBe("/mine/\n");
  });

  it("offers no Undo for a repository that is no longer open", async () => {
    const { view, dialog } = await openCreate();
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(view.getByRole("button", { name: "Undo" })).toBeTruthy());
    await repo.open(MOCK_TOOLS_ROOT);
    await waitFor(() => expect(view.queryByRole("button", { name: "Undo" })).toBeNull());
  });

  it("says that the files go away for the others before it stops tracking them", async () => {
    const { view, dialog: create } = await openCreate();
    await fireEvent.click(create.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(view.getByText(/2 files are in Git although/)).toBeTruthy());
    await fireEvent.click(view.getByRole("button", { name: "Stop tracking…" }));
    const dialog = view.container.querySelector("dialog.stop") as HTMLElement;
    expect(dialog.textContent).toContain("For everybody else they are deleted at their next pull");
    expect(dialog.textContent).toContain("Game/Saved/Logs/ShafaqGame.log");
    expect(sent("stop_tracking")).toEqual([]);
    await fireEvent.click(within(dialog).getByRole("button", { name: "Stop tracking" }));
    await waitFor(() => expect(view.queryByText(/files are in Git although/)).toBeNull());
    expect((sent("stop_tracking")[0].args.paths as string[]).length).toBe(2);
  });

  it("tells which line hides a file, and that a rule does nothing for a tracked one", async () => {
    const { view, dialog } = await openCreate();
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(view.getByText(/It is not committed/)).toBeTruthy());
    const field = view.getByLabelText("File or folder");
    const ask = async (path: string) => {
      await fireEvent.input(field, { target: { value: path } });
      await fireEvent.submit(field.closest("form") as HTMLFormElement);
    };
    await ask("Game\\Saved\\new.sav");
    await waitFor(() => expect(view.getByText(/Ignored by line 2 of/)).toBeTruthy());
    await ask("Game/Saved/Logs/ShafaqGame.log");
    await waitFor(() => expect(view.getByText(/is in Git already/)).toBeTruthy());
    await ask("README.md");
    await waitFor(() => expect(view.getByText(/No rule hides it/)).toBeTruthy());
  });

  it("shows only the answer to the last question", async () => {
    const view = await screen();
    const field = view.getByLabelText("File or folder");
    const first = holdMock("why_ignored");
    await fireEvent.input(field, { target: { value: "README.md" } });
    await fireEvent.submit(field.closest("form") as HTMLFormElement);
    await fireEvent.input(field, { target: { value: "other.txt" } });
    expect(view.queryByText(/No rule hides it/)).toBeNull();
    first();
    await Promise.resolve();
    await new Promise((r) => setTimeout(r, 20));
    expect(view.queryByText(/No rule hides it/)).toBeNull();
  });

  it("tries a rule without writing it", async () => {
    const view = await screen();
    const field = view.getByLabelText("Rule");
    await fireEvent.input(field, { target: { value: "/Game/Saved/" } });
    await fireEvent.submit(field.closest("form") as HTMLFormElement);
    await waitFor(() => expect(view.getByText("Would hide 1 new file")).toBeTruthy());
    expect(view.getByText(/2 files that are already in Git match/)).toBeTruthy();
    expect(sent("create_repo_file")).toEqual([]);
  });

  it("says when the files could not be read, and tries again", async () => {
    failMock("repo_files", { kind: "process", message: "the folder could not be read" });
    const view = render(RepoFiles);
    await waitFor(() => expect(view.getByText("the folder could not be read")).toBeTruthy());
    await fireEvent.click(view.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(view.getByText(".gitignore")).toBeTruthy());
  });
});
