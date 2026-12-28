import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { closeMenu } from "../lib/menu";
import { MOCK_ROOT, answerMock, mockAddFile, mockCalls, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Changes from "./Changes.svelte";

const text = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, " ").trim() ?? "";
const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);
const boxes = () => [...document.querySelectorAll<HTMLElement>(".ctx")];
const labels = (box: Element) => [...box.querySelectorAll(".ctx-item bdi")].map(text);
const item = (box: Element, label: string) =>
  [...box.querySelectorAll<HTMLElement>(".ctx-item")].find((e) => text(e.querySelector("bdi")) === label)!;

beforeEach(async () => {
  resetMock();
  toasts.clear();
  changes.filter = "";
  await repo.open(MOCK_ROOT);
  await changes.refresh();
});
afterEach(() => closeMenu(false));

describe("Ignore from the menu of a new file", () => {
  async function opened() {
    const view = render(Changes);
    await waitFor(() => expect(changes.unstaged.length).toBeGreaterThan(0));
    const path = changes.unstaged.find((e) => e.unstaged === "?")!.path;
    const row = () => view.container.querySelector<HTMLElement>(`[data-key="unstaged:${path}"] [data-row-button]`)!;
    await waitFor(() => expect(row()).toBeTruthy());
    await fireEvent.contextMenu(row());
    await fireEvent.click(item(boxes()[0], "Ignore"));
    return { view, path, menu: boxes()[1] };
  }

  it("offers the file, its kind and its folder, also only for this computer", async () => {
    const { path, menu } = await opened();
    const folder = path.slice(0, path.lastIndexOf("/") + 1);
    expect(labels(menu)).toEqual([
      "This file",
      "All .md files (1)",
      `Folder ${folder}`,
      "This file, only on this computer",
      "All .md files, only on this computer",
      `Folder ${folder}, only on this computer`,
    ]);
  });

  it("names the rule, and Undo takes it back", async () => {
    const { path, menu } = await opened();
    await fireEvent.click(item(menu, "All .md files (1)"));
    await waitFor(() => expect(toasts.items.at(-1)?.message).toBe("Added *.md to .gitignore."));
    expect(sent("ignore")).toEqual([{ paths: [path], target: "kind", onlyHere: false }]);
    await waitFor(() => expect(changes.unstaged.some((e) => e.path === path)).toBe(false));
    toasts.items.at(-1)!.action!.run();
    await waitFor(() => expect(sent("undo_ignore")).toHaveLength(1));
    expect(sent("undo_ignore")[0]).toMatchObject({ added: "*.md\n", onlyHere: false });
    await waitFor(() => expect(changes.unstaged.some((e) => e.path === path)).toBe(true));
  });

  it("says that a rule stays on this computer", async () => {
    const { menu } = await opened();
    await fireEvent.click(item(menu, "This file, only on this computer"));
    await waitFor(() => expect(sent("ignore")[0]).toMatchObject({ target: "file", onlyHere: true }));
    await waitFor(() => expect(toasts.items.at(-1)?.message).toMatch(/^Ignored .+ only on this computer\.$/));
  });

  it("names the line that brings the file back", async () => {
    const { view, menu } = await opened();
    answerMock("ignore")({
      rules: ["*.md"],
      added: "*.md\n",
      created: false,
      shownBy: { source: ".gitignore", line: 14, pattern: "!*.md", ignores: false },
    });
    await fireEvent.click(item(menu, "All .md files (1)"));
    const dialog = await waitFor(() => {
      const found = view.container.querySelector<HTMLElement>("#ignore-back[open]");
      expect(found).toBeTruthy();
      return found!;
    });
    expect(text(dialog)).toContain("Line 14 of .gitignore, !*.md, brings it back.");
    await fireEvent.click(within(dialog).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(sent("undo_ignore")).toHaveLength(1));
  });

  it("is not there for a file that Git holds", async () => {
    const view = render(Changes);
    const key = "unstaged:Config/DefaultEngine.ini";
    const row = await waitFor(() => {
      const found = view.container.querySelector<HTMLElement>(`[data-key="${key}"] [data-row-button]`);
      expect(found).toBeTruthy();
      return found!;
    });
    await fireEvent.contextMenu(row);
    expect(labels(boxes()[0])).not.toContain("Ignore");
  });
});

describe("the personal files of a tool", () => {
  it.each([
    ["Game/Game.vcxproj.user", "kind"],
    [".vscode/settings.json", "folder"],
    [".idea/runConfigurations/Game.xml", "file"],
    [".claude/settings.local.json", "file"],
  ])("%s is first offered to be ignored only here", async (path, target) => {
    mockAddFile(path);
    await changes.refresh();
    changes.filter = path;
    const view = render(Changes);
    const row = () => view.container.querySelector<HTMLElement>(`[data-key="unstaged:${path}"] [data-row-button]`)!;
    await waitFor(() => expect(row()).toBeTruthy());
    await fireEvent.contextMenu(row());
    expect(labels(boxes()[0])[0]).toBe("Ignore only on this computer");
    await fireEvent.click(item(boxes()[0], "Ignore only on this computer"));
    await waitFor(() => expect(sent("ignore")).toEqual([{ paths: [path], target, onlyHere: true }]));
  });
});
