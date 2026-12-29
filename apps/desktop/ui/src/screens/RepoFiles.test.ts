import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import * as api from "../lib/api";
import { kept } from "../lib/components/CreateFileDialog.svelte";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, answerMock, failMock, mockAddFile, holdMock, mockCalls, mockEmitRepoChanged, mockUnprotected, resetMock } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { changes } from "../lib/stores/changes.svelte";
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
    kept.clear();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    mockCalls.length = 0;
  });

  it("protects the types that are chosen, asks first about files that are in Git, and offers Undo", async () => {
    mockUnprotected([
      { ending: ".fbx", files: 48, bytes: 2_040_109_466, inGit: 0 },
      { ending: ".uasset", files: 9116, bytes: 7_408_818_586, inGit: 212 },
    ]);
    const view = await screen();
    await fireEvent.click(await view.findByRole("button", { name: "Protect file types…" }));
    const dialog = within(document.querySelector("dialog[aria-labelledby=protect-title]") as HTMLElement);
    await waitFor(() => expect(dialog.getByText("9,116 files, 6.9 GB")).toBeTruthy());
    expect((dialog.getByRole("checkbox", { name: /\.uasset/ }) as HTMLInputElement).checked).toBe(true);
    expect((dialog.getByRole("checkbox", { name: /\.fbx/ }) as HTMLInputElement).checked).toBe(false);
    await fireEvent.click(dialog.getByRole("button", { name: "Write 1 rule" }));
    await waitFor(() => expect(dialog.getByText("212 assets are already in Git without LFS")).toBeTruthy());
    expect(sent("protect")).toEqual([]);
    await fireEvent.click(dialog.getByRole("button", { name: "Only write the rules" }));
    await waitFor(() => expect(view.getByText(/Written for 1 type\./)).toBeTruthy());
    expect(sent("protect")[0].args).toMatchObject({ endings: [".uasset"] });
    await fireEvent.click(view.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(sent("undo_protect")).toHaveLength(1));
    expect(sent("undo_protect")[0].args).toMatchObject({ created: true });
  });

  it("offers no protection where every type has its rule", async () => {
    const view = await screen();
    await waitFor(() => expect(sent("unprotected")).toHaveLength(1));
    expect(view.queryByRole("button", { name: "Protect file types…" })).toBeNull();
  });

  it("says of each file whether it is there", async () => {
    const view = await screen();
    expect(row(view, ".gitignore").getByText(/^Missing/)).toBeTruthy();
    expect(row(view, "README.md").getByText("Found.")).toBeTruthy();
    expect(row(view, "README.md").queryByRole("button", { name: /^(Create|Choose)/ })).toBeNull();
    expect(view.getByText(/not needed/).textContent).toContain(".mailmap");
  });

  it("names a file that Git can't read as what it is, and offers no second one", async () => {
    await repo.open(MOCK_TOOLS_ROOT);
    const view = await screen();
    expect(row(view, ".gitignore").getByText(/saved as UTF-16/)).toBeTruthy();
    expect(row(view, ".gitignore").queryByRole("button", { name: /^Create/ })).toBeNull();
    expect(row(view, ".gitattributes").getByText(/\.gitattributes\.txt/)).toBeTruthy();
  });

  it("warns only about a missing file that most repositories need", async () => {
    const view = await screen();
    const warns = (name: string) => row(view, name).getByText(name).closest("li")!.querySelector(".state.look") !== null;
    expect([".gitignore", ".editorconfig"].map(warns)).toEqual([true, true]);
    expect(["README.md", "LICENSE", "CONTRIBUTING.md", "CODEOWNERS"].map(warns)).toEqual([false, false, false, false]);
  });

  it("recommends no licence, and writes one only after it was chosen and read", async () => {
    const view = await screen();
    expect(row(view, "LICENSE").getByText(/normally has none/)).toBeTruthy();
    await fireEvent.click(row(view, "LICENSE").getByRole("button", { name: "Choose LICENSE" }));
    const choose = within(view.container.querySelector("dialog.licence") as HTMLElement);
    expect((choose.getByRole("radio", { name: /No licence/ }) as HTMLInputElement).checked).toBe(true);
    await fireEvent.click(choose.getByRole("radio", { name: /^MIT/ }));
    const go = choose.getByRole("button", { name: "Continue" }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    await fireEvent.input(choose.getByLabelText("Who owns the work"), { target: { value: " My Studio " } });
    await fireEvent.submit(go.closest("form") as HTMLFormElement);
    const dialog = within(view.container.querySelector("dialog.create") as HTMLElement);
    const text = dialog.getByLabelText("Text of the file") as HTMLTextAreaElement;
    await waitFor(() => expect(text.value).toContain(`${new Date().getFullYear()} My Studio`));
    expect(sent("create_repo_file")).toEqual([]);
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(row(view, "LICENSE").getByText("Found.")).toBeTruthy());
  });

  it("leaves the repository without a licence when none is chosen", async () => {
    const view = await screen();
    await fireEvent.click(row(view, "LICENSE").getByRole("button", { name: "Choose LICENSE" }));
    const choose = view.container.querySelector("dialog.licence") as HTMLDialogElement;
    await fireEvent.submit(choose.querySelector("form") as HTMLFormElement);
    await waitFor(() => expect(choose.hasAttribute("open")).toBe(false));
    expect(sent("licence_text").length + sent("create_repo_file").length).toBe(0);
  });

  it("adds only the chosen rules to a .gitignore, and takes them back", async () => {
    const { view, dialog: create, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "/mine/\n/Game/Saved/\n" } });
    await fireEvent.click(create.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(row(view, ".gitignore").getByText(/6 usual rules are not in it/)).toBeTruthy());
    await fireEvent.click(row(view, ".gitignore").getByRole("button", { name: "Add rules to .gitignore" }));
    const dialog = within(view.container.querySelector("dialog.rules") as HTMLElement);
    const box = (rule: string) => dialog.getByRole("checkbox", { name: new RegExp(rule) }) as HTMLInputElement;
    // Leaving out the built programs has a price, so a person ticks that one.
    expect([box("/Game/Binaries/").checked, box("/Game/Intermediate/ ").checked]).toEqual([false, true]);
    await waitFor(() => expect(dialog.getAllByText(/Hides 1 new file/).length).toBe(2));
    await fireEvent.click(box("/Game/.vs/"));
    await fireEvent.submit(dialog.getByRole("button", { name: "Add 4 rules" }).closest("form") as HTMLFormElement);
    await waitFor(() => expect(view.getByText(/Added 4 rules to .gitignore/)).toBeTruthy());
    expect(sent("add_rules")[0].args.rules).toEqual([
      "/Game/Intermediate/",
      "/Game/DerivedDataCache/",
      "/Game/Plugins/**/Intermediate/",
      "/Game/*.sln",
    ]);
    await fireEvent.click(view.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(row(view, ".gitignore").getByText(/6 usual rules/)).toBeTruthy());
  });

  it("names a usual rule that a line with ! leaves out", async () => {
    const { view, dialog: create, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "/Game/Saved/\n!/Game/Binaries/\n" } });
    await fireEvent.click(create.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(row(view, ".gitignore").getByText(/5 usual rules are not in it/)).toBeTruthy());
    expect(
      row(view, ".gitignore").getByText(/\/Game\/Binaries\/ is left out: it would hide what !\/Game\/Binaries\/ keeps/),
    ).toBeTruthy();
  });

  it("counts only the rules that were really added", async () => {
    const { view, dialog: create, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "/Game/Saved/\n" } });
    await fireEvent.click(create.getByRole("button", { name: "Create file" }));
    const openRules = async (missing: number) => {
      await waitFor(() => expect(row(view, ".gitignore").getByText(new RegExp(`${missing} usual rules`))).toBeTruthy());
      await fireEvent.click(row(view, ".gitignore").getByRole("button", { name: "Add rules to .gitignore" }));
      return within(view.container.querySelector("dialog.rules") as HTMLElement);
    };
    const submit = (dialog: Awaited<ReturnType<typeof openRules>>) =>
      fireEvent.submit(dialog.getByRole("button", { name: /^Add \d/ }).closest("form") as HTMLFormElement);
    // Another program writes one of them, and then the rest, while the dialog is open.
    let dialog = await openRules(6);
    await api.addRules(["/Game/Intermediate/"]);
    await submit(dialog);
    await waitFor(() => expect(view.getByText(/Added 4 rules to .gitignore/)).toBeTruthy());
    await fireEvent.click(view.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(view.queryByText(/Added 4 rules/)).toBeNull());
    dialog = await openRules(5);
    await api.addRules(sent("add_rules")[1].args.rules as string[]);
    await submit(dialog);
    await waitFor(() => expect(view.container.querySelector("dialog.rules")!.hasAttribute("open")).toBe(false));
    expect(view.queryByText(/Added/)).toBeNull();
  });

  it("keeps what is typed while the suggestion is still on its way", async () => {
    const answer = answerMock("suggest_repo_file");
    const view = await screen();
    await fireEvent.click(row(view, ".gitignore").getByRole("button", { name: "Create .gitignore" }));
    const dialog = within(view.container.querySelector("dialog.create") as HTMLElement);
    const text = () => dialog.getByLabelText("Text of the file") as HTMLTextAreaElement;
    await fireEvent.input(text(), { target: { value: "# mine\n" } });
    answer("# late\n");
    await waitFor(() => expect(dialog.getByRole("button", { name: "Replace my text" })).toBeTruthy());
    expect(text().value).toBe("# mine\n");
  });

  it("keeps a text that the person changed when the dialog closes, until the file is there", async () => {
    const { view, dialog, text } = await openCreate();
    const suggested = text().value;
    await fireEvent.input(text(), { target: { value: "# mine\n" } });
    await fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    const open = () => fireEvent.click(row(view, ".gitignore").getByRole("button", { name: "Create .gitignore" }));
    await open();
    await waitFor(() => expect(text().value).toBe("# mine\n"));
    // The suggestion is one click away.
    await fireEvent.click(dialog.getByRole("button", { name: "Replace my text" }));
    await waitFor(() => expect(text().value).toBe(suggested));
    await fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    await open();
    await waitFor(() => expect(text().value).toBe(suggested));
    expect(dialog.queryByRole("button", { name: "Replace my text" })).toBeNull();
    expect(sent("create_repo_file")).toEqual([]);
  });

  it("keeps the text also when Esc closes the dialog", async () => {
    const { view, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "# typed\n" } });
    // What a browser does for Esc: cancel, and then it closes the dialog itself.
    const el = view.container.querySelector<HTMLDialogElement>("dialog.create")!;
    if (await fireEvent(el, new Event("cancel", { cancelable: true }))) {
      el.removeAttribute("open");
      await fireEvent(el, new Event("close"));
    }
    const again = await openAgain(view);
    await waitFor(() => expect(again.text().value).toBe("# typed\n"));
  });

  const openAgain = async (view: Awaited<ReturnType<typeof screen>>) => {
    await fireEvent.click(row(view, ".gitignore").getByRole("button", { name: "Create .gitignore" }));
    const dialog = within(view.container.querySelector("dialog.create") as HTMLElement);
    return { dialog, text: () => dialog.getByLabelText("Text of the file") as HTMLTextAreaElement };
  };

  it("keeps the text also when another screen was shown in between", async () => {
    const { view, dialog, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "# typed\n" } });
    await fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    view.unmount();
    const again = await openAgain(await screen());
    await waitFor(() => expect(again.text().value).toBe("# typed\n"));
  });

  it("keeps the text of one licence out of another", async () => {
    const view = await screen();
    const choose = async (name: RegExp) => {
      await fireEvent.click(row(view, "LICENSE").getByRole("button", { name: "Choose LICENSE" }));
      const dialog = within(view.container.querySelector("dialog.licence") as HTMLElement);
      await fireEvent.click(dialog.getByRole("radio", { name }));
      // Only the MIT licence names somebody.
      const holder = dialog.queryByLabelText("Who owns the work");
      if (holder) await fireEvent.input(holder, { target: { value: "A" } });
      await fireEvent.submit(view.container.querySelector("dialog.licence form") as HTMLFormElement);
      return within(view.container.querySelector("dialog.create") as HTMLElement);
    };
    let create = await choose(/^MIT/);
    const text = () => create.getByLabelText("Text of the file") as HTMLTextAreaElement;
    await waitFor(() => expect(text().value).toContain("MIT"));
    await fireEvent.input(text(), { target: { value: "my MIT\n" } });
    await fireEvent.click(create.getByRole("button", { name: "Cancel" }));
    create = await choose(/^Apache/);
    await waitFor(() => expect(text().value).not.toBe(""));
    expect(text().value).not.toContain("my MIT");
  });

  it("keeps the text and says why when writing fails after the dialog was closed", async () => {
    const { view, dialog, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "# late\n" } });
    const release = holdMock("create_repo_file");
    failMock("create_repo_file", { kind: "process", message: "the disk is full" });
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await fireEvent.click(dialog.getByRole("button", { name: "Close" }));
    release();
    await waitFor(() => expect(toasts.items.map((t) => t.message).join()).toContain("the disk is full"));
    const again = await openAgain(view);
    await waitFor(() => expect(again.text().value).toBe("# late\n"));
  });

  it("a late suggestion does not replace the kept text", async () => {
    const { view, dialog, text } = await openCreate();
    await fireEvent.input(text(), { target: { value: "# kept\n" } });
    await fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    const release = holdMock("suggest_repo_file");
    await fireEvent.click(row(view, ".editorconfig").getByRole("button", { name: "Create .editorconfig" }));
    await fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    const again = await openAgain(view);
    release();
    await new Promise((done) => setTimeout(done, 30));
    expect(again.text().value).toBe("# kept\n");
  });

  it("shows the whole text and what it hides, and writes nothing before Create", async () => {
    const { dialog, text } = await openCreate();
    expect(text().value).toContain("/Game/Saved/");
    await waitFor(() => expect(dialog.getByText(/Hides 3 new files/)).toBeTruthy());
    expect(sent("create_repo_file")).toEqual([]);
  });

  it("opens with Cancel in focus", async () => {
    const { dialog } = await openCreate();
    await waitFor(() => expect(document.activeElement).toBe(dialog.getByRole("button", { name: "Cancel" })));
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

  describe("after leaving the screen and coming back", () => {
    async function createdAndLeft() {
      const { view, dialog } = await openCreate();
      await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
      await waitFor(() => expect(view.getByText(/Created \.gitignore/)).toBeTruthy());
      view.unmount();
    }

    it("still offers Undo for what was created", async () => {
      await createdAndLeft();
      const view = await screen();
      expect(view.getByText(/Created \.gitignore/)).toBeTruthy();
      await fireEvent.click(view.getByRole("button", { name: "Undo" }));
      await waitFor(() => expect(row(view, ".gitignore").getByText(/^Missing/)).toBeTruthy());
      expect(view.queryByText(/Created/)).toBeNull();
    });

    it("offers none once the file was changed", async () => {
      await createdAndLeft();
      await api.addRules(["/mine/"]);
      const view = await screen();
      await waitFor(() => expect(view.queryByRole("button", { name: "Undo" })).toBeNull());
    });

    it("keeps Undo when it could not be checked: the backend looks again anyway", async () => {
      await createdAndLeft();
      failMock("can_undo_repo_file", { kind: "io", message: "no" });
      const view = await screen();
      await waitFor(() => expect(sent("can_undo_repo_file").length).toBeGreaterThan(0));
      expect(view.getByRole("button", { name: "Undo" })).toBeTruthy();
    });
  });

  it("Show in Changes marks the file, also when a filter would hide it", async () => {
    const { view, dialog } = await openCreate();
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(view.getByText(/Created \.gitignore/)).toBeTruthy());
    mockAddFile(".gitignore");
    changes.filter = "Hero";
    await fireEvent.click(view.getByRole("button", { name: "Show in Changes" }));
    expect(route.current).toBe("changes");
    await waitFor(() => expect(changes.selected).toEqual({ path: ".gitignore", side: "unstaged" }));
    expect(changes.filter).toBe("");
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
    expect(toasts.items.at(-1)?.message).toContain("unstage in Changes to take it back");
  });

  it("tells which line hides a file, and that a rule does nothing for a tracked one", async () => {
    const { view, dialog } = await openCreate();
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(view.getByText(/It is not committed/)).toBeTruthy());
    const field = view.getByLabelText("File, folder or rule");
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

  it("says whose list a rule outside the repository is in, without the folder", async () => {
    const view = await screen();
    const field = view.getByLabelText("File, folder or rule");
    const ask = async (source: string) => {
      answerMock("why_ignored")({ tracked: false, rule: { source, line: 3, pattern: "*.bak", ignores: true } });
      await fireEvent.input(field, { target: { value: "a.bak" } });
      await fireEvent.submit(field.closest("form") as HTMLFormElement);
    };
    await ask("C:/Users/somebody/.config/git/ignore");
    await waitFor(() => expect(view.getByText(/Ignored by line 3 of/).textContent).toContain("your own list for all repositories"));
    expect(view.container.textContent).not.toContain("somebody");
    for (const source of [".git/info/exclude", "C:/Users/somebody/Game/.git/info/exclude"]) {
      await ask(source);
      await waitFor(() =>
        expect(view.getByText(/Ignored by line 3 of/).textContent).toContain(".git/info/exclude (only on this computer)"),
      );
      expect(view.container.textContent).not.toContain("somebody");
    }
  });

  it("shows only the answer to the last question", async () => {
    const view = await screen();
    const field = view.getByLabelText("File, folder or rule");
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
    const field = view.getByLabelText("File, folder or rule");
    await fireEvent.input(field, { target: { value: "/Game/Saved/" } });
    await fireEvent.submit(field.closest("form") as HTMLFormElement);
    await waitFor(() => expect(view.getByText("Would hide 1 new file")).toBeTruthy());
    expect(view.getByText(/2 files that are already in Git match/)).toBeTruthy();
    expect(sent("create_repo_file")).toEqual([]);
  });

  it("offers to add a rule that was tried, or to open the file with the line", async () => {
    const { view, dialog } = await openCreate();
    await fireEvent.click(dialog.getByRole("button", { name: "Create file" }));
    await waitFor(() => expect(view.getByText(/It is not committed/)).toBeTruthy());
    const field = view.getByLabelText("File, folder or rule");
    const ask = async (value: string) => {
      await fireEvent.input(field, { target: { value } });
      await fireEvent.submit(field.closest("form") as HTMLFormElement);
    };
    await ask("Game/Saved/new.sav");
    await fireEvent.click(await view.findByRole("button", { name: "Open .gitignore" }));
    await waitFor(() => expect(sent("open_file")).not.toEqual([]));
    expect(sent("open_file").at(-1)!.args).toEqual({ path: ".gitignore" });

    answerMock("preview_rules")({ hidden: { total: 37, paths: ["a.tmp", "b.tmp"] }, tracked: { total: 0, paths: [] } });
    await ask("*.tmp");
    await view.findByText("Would hide 37 new files");
    expect(sent("why_ignored")).toHaveLength(1);
    await fireEvent.click(view.getByRole("button", { name: "Add to .gitignore…" }));
    const rules = within(view.container.querySelector("dialog.rules") as HTMLElement);
    expect(rules.getByRole("checkbox", { name: /\*\.tmp/ })).toBeTruthy();
    // The dialog has counted: the next answer is for the field.
    await rules.findByText(/^Hides /);

    answerMock("why_ignored")({ tracked: false, rule: null });
    answerMock("preview_rules")({ hidden: { total: 3, paths: ["Drafts/a", "Drafts/b"] }, tracked: { total: 0, paths: [] } });
    await ask("Drafts/");
    await view.findByText("As a rule it would hide 3 new files");
    expect(view.getByText("No rule hides it.")).toBeTruthy();
  });

  it("says when the files could not be read, and tries again", async () => {
    failMock("repo_files", { kind: "process", message: "the folder could not be read" });
    const view = render(RepoFiles);
    await waitFor(() => expect(view.getByText("the folder could not be read")).toBeTruthy());
    await fireEvent.click(view.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(view.getByText(".gitignore")).toBeTruthy());
  });

  describe("when another program changes the files", () => {
    beforeEach(() => changes.startWatching());
    afterEach(() => changes.stopWatching());

    it("reads them again, and asks again why a file is ignored", async () => {
      const view = await screen();
      const field = view.getByLabelText("File, folder or rule");
      await fireEvent.input(field, { target: { value: "Game/Saved/new.sav" } });
      await fireEvent.submit(field.closest("form") as HTMLFormElement);
      await waitFor(() => expect(view.getByText(/No rule hides it/)).toBeTruthy());
      await api.createRepoFile("gitignore", "/Game/Saved/\n");
      mockEmitRepoChanged();
      await waitFor(() => expect(row(view, ".gitignore").getByText(/^Found/)).toBeTruthy());
      await waitFor(() => expect(view.getByText(/Ignored by line 1 of/)).toBeTruthy());
    });

    it("keeps the list when they could not be read", async () => {
      const view = await screen();
      mockCalls.length = 0;
      failMock("repo_files", { kind: "process", message: "the folder could not be read" });
      mockEmitRepoChanged();
      await waitFor(() => expect(sent("repo_files")).toHaveLength(1));
      await waitFor(() => expect(toasts.items.some((i) => i.message.includes("could not be read"))).toBe(true));
      expect(row(view, "README.md").getByText("Found.")).toBeTruthy();
      expect(view.queryByRole("button", { name: "Try again" })).toBeNull();
    });

    it("asks for nothing after the screen was closed", async () => {
      const view = await screen();
      view.unmount();
      mockCalls.length = 0;
      mockEmitRepoChanged();
      await waitFor(() => expect(sent("get_status")).toHaveLength(1));
      expect(sent("repo_files")).toEqual([]);
    });
  });
});
