import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_ROOT, answerMock, failMock, holdMock, mockCalls, mockGitCase, resetMock } from "../mock";
import type { MockGitCase } from "../mock";
import { route } from "../route.svelte";
import { branches } from "../stores/branches.svelte";
import { changes } from "../stores/changes.svelte";
import { repo } from "../stores/repo.svelte";
import { sync } from "../stores/sync.svelte";
import { toasts } from "../stores/toast.svelte";
import CombineDialog from "./CombineDialog.svelte";

const called = (command: string) => mockCalls.filter((c) => c.command === command);
const messages = () => toasts.items.map((t) => t.message);

/** Opens the repository in `which` and pulls: both sides have new commits. */
async function pulled(which: MockGitCase) {
  resetMock();
  toasts.clear();
  mockGitCase(which);
  await repo.open(MOCK_ROOT);
  await repo.refreshHead();
  await changes.refresh();
  const { container } = render(CombineDialog);
  const dialog = container.querySelector("dialog")!;
  await sync.run("pull");
  await waitFor(() => expect(dialog.open).toBe(true));
  return { dialog, view: within(dialog) };
}

describe("Combine", () => {
  beforeEach(() => route.go("history"));
  afterEach(() => mockGitCase(null));

  it("shows what will happen before anything is changed", async () => {
    const { view } = await pulled("diverged");
    expect(view.getByRole("heading", { name: "You and the server both have new commits" })).toBeTruthy();
    expect(view.getByText(/Your 2 commits and the 3 from the server stay as they are\. Nothing is pushed\./)).toBeTruthy();
    expect(view.getByText("3 commits come from the server")).toBeTruthy();
    expect(view.getByText("fix(ai): archer keeps its distance")).toBeTruthy();
    expect(view.getByText("5 files change")).toBeTruthy();
    expect(view.getByText("None of them is a file that you changed.")).toBeTruthy();
    expect(called("combine")).toHaveLength(0);
    // The dialog is the answer: no error beside it.
    expect(toasts.items).toHaveLength(0);
  });

  it.each([
    ["diverged", "Cancel"],
    ["diverged-dirty", "Close"],
  ] as const)("opens with the harmless button in focus (%s)", async (which, name) => {
    const { view } = await pulled(which);
    await waitFor(() => expect(document.activeElement).toBe(view.getByRole("button", { name })));
  });

  it("lists all files when asked", async () => {
    const { view } = await pulled("diverged");
    expect(view.queryByText("Content/Maps/L_Spawn.umap")).toBeNull();
    await fireEvent.click(view.getByRole("button", { name: "and 3 more" }));
    expect(view.getByText("Content/Maps/L_Spawn.umap")).toBeTruthy();
  });

  it("changes nothing on Cancel", async () => {
    const { dialog, view } = await pulled("diverged");
    await fireEvent.click(view.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(dialog.open).toBe(false));
    expect(called("combine")).toHaveLength(0);
  });

  it("combines exactly what was shown, and says it is not pushed", async () => {
    const { dialog, view } = await pulled("diverged");
    await fireEvent.click(view.getByRole("button", { name: "Combine" }));
    await waitFor(() => expect(dialog.open).toBe(false));
    expect(called("combine")[0].args).toMatchObject({ ours: "a".repeat(40), theirs: "b".repeat(40) });
    expect(messages()).toContain("Combined with 3 commits from the server. Not pushed yet.");
    await waitFor(() => expect(repo.head).toMatchObject({ ahead: 3, behind: 0 }));
    expect(called("push")).toHaveLength(0);
  });

  it("starts only once, and other syncs wait", async () => {
    const { dialog, view } = await pulled("diverged");
    const release = holdMock("combine");
    const button = view.getByRole("button", { name: "Combine" });
    await fireEvent.click(button);
    await fireEvent.click(button);
    expect(sync.waiting).toBe("Wait until the combine is done");
    expect(await sync.run("fetch")).toBe(false);
    release();
    await waitFor(() => expect(dialog.open).toBe(false));
    expect(called("combine")).toHaveLength(1);
    expect(sync.waiting).toBeNull();
  });

  it("does not offer it when a file was changed on both sides", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    const { view } = await pulled("diverged-both");
    expect(view.getByRole("heading", { name: "Gate can't combine these" })).toBeTruthy();
    expect(view.getByText("One file was changed by you and on the server. Gate did not change anything.")).toBeTruthy();
    const row = view.getByText("Content/Maps/L_HeroLevel.umap").closest("li")!;
    expect(row.textContent).toContain("you, and Omar Saleh");
    expect(view.queryByRole("button", { name: "Combine" })).toBeNull();
    await fireEvent.click(view.getByRole("button", { name: "Copy command" }));
    expect(writeText).toHaveBeenCalledWith(expect.stringMatching(/^git merge origin\//));
    vi.unstubAllGlobals();
  });

  it("says how to go on when two names are one file on Windows, and offers no git command", async () => {
    const { view } = await pulled("diverged-name");
    expect(view.getByRole("heading", { name: "Gate can't combine these" })).toBeTruthy();
    const row = view.getByText("Config/hero.ini").closest("li")!;
    expect(row.textContent).toContain("yours is Config/Hero.ini");
    expect(row.textContent).toContain("Omar Saleh");
    expect(view.getByText(/Give yours another name, commit, and pull again/)).toBeTruthy();
    // git itself would lose one of the two in the folder.
    expect(view.queryByText(/^git merge/)).toBeNull();
    expect(view.queryByRole("button", { name: "Copy command" })).toBeNull();
    expect(view.queryByRole("button", { name: "Combine" })).toBeNull();
  });

  // To commit first is no way out: then both sides have changed the file for good.
  it.each(["diverged-dirty", "behind-dirty"] as const)("names who else changed a file with open changes (%s)", async (which) => {
    const { dialog, view } = await pulled(which);
    const name = changes.view!.entries[0].path.split("/").pop();
    expect(view.getByRole("heading", { name: "You and the server both changed one file" })).toBeTruthy();
    const said = dialog.textContent!.replace(/\s+/g, " ");
    expect(said).toContain(`${name} has changes that you have not committed. Omar Saleh changed it on the server too. Gate did not change anything.`);
    expect(said).toContain("Only one version can stay. Talk to Omar Saleh before you go on.");
    expect(said).not.toMatch(/stash|commit first/i);
    expect(toasts.items).toHaveLength(0);
    expect(view.queryByRole("button", { name: "Combine" })).toBeNull();
    await fireEvent.click(view.getByRole("button", { name: "Show the file" }));
    await waitFor(() => expect(dialog.open).toBe(false));
    expect(route.current).toBe("changes");
    expect(changes.selected?.path).toBe(changes.view!.entries[0].path);
  });

  it("leaves the person out when git names nobody, and counts several files", async () => {
    const { dialog } = await pulled("diverged-dirty");
    const file = sync.plan!.inTheWay[0];
    sync.plan = { ...sync.plan!, inTheWay: [{ ...file, authorName: "" }, { ...file, path: "Config/a.ini", authorName: "" }] };
    await waitFor(() => expect(dialog.textContent).toContain("You and the server both changed 2 files"));
    const said = dialog.textContent!.replace(/\s+/g, " ");
    expect(said).toContain("2 files have changes that you have not committed. They changed on the server too.");
    expect(said).toContain("Only one version of each can stay.");
    expect(said).not.toContain("Talk to");
  });

  it("keeps git's words when a pull is refused for another reason", async () => {
    resetMock();
    toasts.clear();
    mockGitCase(null);
    await repo.open(MOCK_ROOT);
    render(CombineDialog);
    failMock("pull", { kind: "would_overwrite", message: "ignored files are in the way" });
    await sync.run("pull");
    expect(sync.plan).toBeNull();
    expect(toasts.items).toHaveLength(1);
  });

  it("tells why when it fails, and closes", async () => {
    const { dialog, view } = await pulled("diverged");
    failMock("combine", { kind: "invalid_input", message: "there are newer commits than the ones shown; look at them first" });
    await fireEvent.click(view.getByRole("button", { name: "Combine" }));
    await waitFor(() => expect(dialog.open).toBe(false));
    expect(messages().join()).toContain("newer commits than the ones shown");
    expect(messages().join()).not.toContain("Combined with");
  });

  it("is gone when another repository is opened", async () => {
    const { dialog } = await pulled("diverged");
    mockGitCase(null);
    await repo.open(MOCK_ROOT);
    await waitFor(() => expect(dialog.open).toBe(false));
  });

  it("lets a version be chosen for each file changed on both sides", async () => {
    const { view } = await pulled("diverged-choose");
    expect(view.getByText(/2 files were changed on both sides\. Choose which version stays\./)).toBeTruthy();
    const go = view.getByRole("button", { name: "Combine" }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    const pick = (file: RegExp, side: string) =>
      fireEvent.click(within(view.getByRole("group", { name: file })).getByRole("radio", { name: new RegExp(side) }));
    await pick(/L_HeroLevel\.umap/, "From the server");
    expect(view.getByText("Choose a version for 1 more file.")).toBeTruthy();
    await pick(/DefaultGame\.ini/, "Mine");
    expect(view.getByText("Every file has a version.")).toBeTruthy();
    await waitFor(() => expect(view.getAllByText(/Omar Saleh, .* · /).length).toBeGreaterThan(0));
    await fireEvent.click(go);
    await waitFor(() => expect(called("combine")).toHaveLength(1));
    expect(called("combine")[0].args.choices).toEqual({
      "Content/Maps/L_HeroLevel.umap": "theirs",
      "Config/DefaultGame.ini": "mine",
    });
  });

  it("asks again after it was closed: no choice is remembered", async () => {
    const { view } = await pulled("diverged-choose");
    await fireEvent.click(view.getAllByRole("radio")[0]);
    await fireEvent.click(view.getByRole("button", { name: "Cancel" }));
    await sync.run("pull");
    await waitFor(() => expect(view.getAllByRole("radio").some((r) => (r as HTMLInputElement).checked)).toBe(false));
  });

  it.each([
    ["Keep mine", "mine"],
    ["Take the server’s version", "theirs"],
  ])("a pull past open changes: %s", async (name, side) => {
    const { dialog, view } = await pulled("behind-dirty");
    expect(view.getByText(/Gate keeps yours for 14 days/)).toBeTruthy();
    await fireEvent.click(view.getByRole("button", { name }));
    await waitFor(() => expect(called("pull_choosing")).toHaveLength(1));
    expect(called("pull_choosing")[0].args.side).toBe(side);
    expect(called("pull_choosing")[0].args.paths).toHaveLength(1);
    await waitFor(() => expect(dialog.open).toBe(false));
    await waitFor(() => expect(messages()[0]).toMatch(/^Pulled from origin\./));
  });

  it.each([
    [null, /^Pulled from origin\. Your version of DefaultEngine\.ini is not back/],
    [{ kind: "files_in_use", message: "in use" }, /^The pull stopped: in use Your version of DefaultEngine\.ini is not back/],
  ])("names a version that did not come back", async (failed, message) => {
    const { view } = await pulled("behind-dirty");
    const answer = answerMock("pull_choosing");
    await fireEvent.click(view.getByRole("button", { name: "Keep mine" }));
    answer({ notBack: ["Config/DefaultEngine.ini"], failed });
    await waitFor(() => expect(messages()[0]).toMatch(message));
  });

  it("offers no version when both sides have commits: a combine comes first", async () => {
    const { view } = await pulled("diverged-dirty");
    expect(view.queryByRole("button", { name: "Keep mine" })).toBeNull();
  });

  describe("with another branch", () => {
    async function asked(from: string, which: MockGitCase | null = null) {
      resetMock();
      toasts.clear();
      mockGitCase(which);
      await repo.open(MOCK_ROOT);
      await repo.refreshHead();
      await Promise.all([branches.refresh(), changes.refresh()]);
      const { container } = render(CombineDialog);
      const dialog = container.querySelector("dialog")!;
      await sync.askUpdate(from);
      return { dialog, view: within(dialog) };
    }

    it("fetches, shows what comes, and brings in exactly that", async () => {
      const { dialog, view } = await asked("origin/main");
      await waitFor(() => expect(dialog.open).toBe(true));
      expect(called("fetch")).toHaveLength(1);
      expect(view.getByRole("heading", { name: "Update feature/hero-level from origin/main" })).toBeTruthy();
      expect(view.getByText("3 commits come from origin/main")).toBeTruthy();
      expect(dialog.textContent).not.toContain("the server");
      await fireEvent.click(view.getByRole("button", { name: "Update" }));
      await waitFor(() => expect(dialog.open).toBe(false));
      expect(called("update_from")[0].args).toMatchObject({ from: "origin/main", ours: "a".repeat(40), theirs: "b".repeat(40) });
      expect(called("combine")).toHaveLength(0);
      expect(messages()).toContain("feature/hero-level now has 3 commits more from origin/main. Not pushed yet.");
    });

    it("asks no server for a local branch, and says when there is nothing new", async () => {
      const { dialog } = await asked("main");
      await waitFor(() => expect(dialog.open).toBe(true));
      expect(called("fetch")).toHaveLength(0);
      await sync.combine();
      await waitFor(() => expect(dialog.open).toBe(false));
      toasts.clear();
      await sync.askUpdate("main");
      expect(dialog.open).toBe(false);
      expect(messages()).toEqual(["feature/hero-level already has everything from main"]);
    });

    it("does not say that everything is there when the two have no commit in common", async () => {
      const { dialog } = await asked("main");
      sync.plan = null;
      toasts.clear();
      failMock("update_preview", { kind: "invalid_input", message: "`a` and `main` have no commit in common" });
      await sync.askUpdate("main");
      expect(dialog.open).toBe(false);
      expect(messages()).toEqual([
        "feature/hero-level and main have no commit in common, so Gate cannot combine them. Nothing was changed.",
      ]);
    });

    it("never offers a pull for open changes that are in the way", async () => {
      const { dialog, view } = await asked("origin/main", "diverged-dirty");
      await waitFor(() => expect(dialog.open).toBe(true));
      expect(view.queryByRole("button", { name: "Keep mine" })).toBeNull();
      expect(view.getByText(/Commit your changes or discard them/)).toBeTruthy();
    });

    it("a pull after it is about the server again", async () => {
      await asked("origin/main");
      sync.plan = null;
      mockGitCase("diverged");
      await repo.open(MOCK_ROOT);
      await repo.refreshHead();
      await sync.run("pull");
      expect(sync.plan).not.toBeNull();
      expect(sync.from).toBeNull();
    });
  });
});
