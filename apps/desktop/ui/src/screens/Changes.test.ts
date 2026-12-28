import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { stagePaths } from "../lib/api";
import { MOCK_ROOT, failMock, holdMock, mockAddFile, mockEditFile, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Changes from "./Changes.svelte";

function section(container: HTMLElement, label: RegExp): string[] {
  // Rows between this header and the next header.
  const rows = [...container.querySelectorAll<HTMLElement>("[data-row]")];
  const out: string[] = [];
  let inside = false;
  for (const r of rows) {
    if (r.dataset.row === "header") {
      inside = label.test(r.textContent ?? "");
      continue;
    }
    if (inside) out.push(r.querySelector("[data-name]")?.textContent ?? "");
  }
  return out;
}

describe("Changes screen", () => {
  beforeEach(async () => {
    resetMock();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("groups staged and unstaged files from the fixture", async () => {
    const { container, getByText } = render(Changes);
    await waitFor(() => expect(getByText("Staged · 2")).toBeTruthy());
    expect(getByText("Changes · 5")).toBeTruthy();
    expect(section(container, /^Staged/)).toEqual(["L_HeroLevel.umap", "BP_HeroDoor.uasset"]);
    expect(section(container, /^Changes/)).toEqual([
      "DefaultEngine.ini",
      "M_Stone.uasset",
      "BP_Enemy_Archer.uasset",
      "OldIntro.txt",
      "مستوى_الكهف.md",
    ]);
  });

  it("Space on a focused row toggles stage", async () => {
    const { getByRole, getByText } = render(Changes);
    const row = getByRole("button", { name: /DefaultEngine\.ini/ });
    row.focus();
    await fireEvent.keyDown(row, { key: " " });
    await waitFor(() => expect(getByText("Staged · 3")).toBeTruthy());
    expect(getByText("Changes · 4")).toBeTruthy();
  });

  describe("the filter", () => {
    const shown = (container: HTMLElement) => section(container, /^Changes/);
    async function type(text: string) {
      const view = render(Changes);
      const input = view.getByLabelText("Filter files");
      await fireEvent.input(input, { target: { value: text } });
      return { ...view, input };
    }

    it.each([
      ["spaces around it", "  M_Stone ", ["M_Stone.uasset"]],
      ["a path from Explorer", "Content\\Materials", ["M_Stone.uasset"]],
      ["a whole path", `${MOCK_ROOT}\\Content\\Materials\\M_Stone.uasset`, ["M_Stone.uasset"]],
      ["a path from Copy as path", `"${MOCK_ROOT.toLowerCase()}\\Content\\Materials\\M_Stone.uasset"`, ["M_Stone.uasset"]],
      ["an Arabic name", "الكهف", ["مستوى_الكهف.md"]],
    ])("finds a file by %s", async (_, text, names) => {
      const { container } = await type(text);
      expect(shown(container)).toEqual(names);
    });

    it("only spaces hide nothing", async () => {
      const { container } = await type("  ");
      expect(shown(container).length).toBe(5);
    });

    it("Down goes to the first file", async () => {
      const { container, input } = await type("M_Stone");
      input.focus();
      await fireEvent.keyDown(input, { key: "ArrowDown" });
      await waitFor(() => expect(document.activeElement?.closest("[data-key]")).toBe(container.querySelector("[data-row=file]")));
      expect(changes.selected?.path).toBe("Content/Materials/M_Stone.uasset");
    });

    it("leaves nothing marked when it hides the marked file", async () => {
      changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
      await type("M_Stone");
      expect(changes.selected).toBeNull();
      expect(changes.diff).toBeNull();
    });

    it("opens with the keyboard in Arabic", async () => {
      const { getByLabelText } = render(Changes);
      await fireEvent.keyDown(window, { key: "ن", code: "KeyK", ctrlKey: true });
      expect(document.activeElement).toBe(getByLabelText("Filter files"));
    });
  });

  it("the keyboard goes to the list after a commit", async () => {
    const { getByLabelText } = render(Changes);
    const summary = getByLabelText("Summary");
    summary.focus();
    await fireEvent.input(summary, { target: { value: "fix: door" } });
    await fireEvent.keyDown(summary, { key: "Enter", ctrlKey: true });
    await waitFor(() => expect(document.activeElement?.matches("[data-row-button]")).toBe(true));
  });

  describe("the keyboard stays with the marked file", () => {
    const focused = () => document.activeElement?.closest<HTMLElement>("[data-key]")?.dataset.key;
    const marked = () => changes.selected && `${changes.selected.side}:${changes.selected.path}`;
    const inSection = (side: "staged" | "unstaged") => changes[side].map((e) => `${side}:${e.path}`);

    async function start(container: HTMLElement, key: string) {
      const button = await waitFor(() => {
        const found = container.querySelector<HTMLElement>(`[data-key="${key}"] [data-row-button]`);
        expect(found).toBeTruthy();
        return found!;
      });
      button.focus();
      await fireEvent.click(button);
      expect(focused()).toBe(key);
    }
    const space = () => fireEvent.keyDown(document.activeElement!, { key: " " });
    async function settled(next: string | undefined) {
      await waitFor(() => {
        expect(marked()).toBe(next);
        expect(focused()).toBe(next);
      });
    }

    it("each Space stages the marked file and goes to the one below", async () => {
      const { container } = render(Changes);
      const before = inSection("unstaged");
      await start(container, before[0]);
      await space();
      await settled(before[1]);
      expect(inSection("unstaged")).toEqual(before.slice(1));
      await space();
      await settled(before[2]);
      expect(inSection("unstaged")).toEqual(before.slice(2));
    });

    it("the last file of a section hands over to the one above", async () => {
      const { container } = render(Changes);
      const before = inSection("unstaged");
      await start(container, before[4]);
      await space();
      await settled(before[3]);
    });

    it("Unstage stays among the staged files, and leaves an empty section without touching the other", async () => {
      const { container } = render(Changes);
      const before = inSection("staged");
      await start(container, before[0]);
      await space();
      await settled(before[1]);
      await space();
      await waitFor(() => expect(changes.staged.length).toBe(0));
      await settled(inSection("unstaged")[0]);
      expect(changes.staged.length).toBe(0);
    });

    it("the check box does the same", async () => {
      const { container } = render(Changes);
      const before = inSection("unstaged");
      await start(container, before[0]);
      await fireEvent.click(container.querySelector(`[data-key="${before[0]}"] input`)!);
      await settled(before[1]);
    });

    it("with a filter it goes to a file that is shown", async () => {
      const { container } = render(Changes);
      changes.filter = "uasset";
      await tick();
      const before = inSection("unstaged");
      expect(before.length).toBe(2);
      await start(container, before[0]);
      await space();
      await settled(before[1]);
    });

    it("stays where it is when git refuses", async () => {
      const { container } = render(Changes);
      const before = inSection("unstaged");
      await start(container, before[1]);
      failMock("stage_paths", { kind: "git", message: "no" });
      await space();
      await waitFor(() => expect(changes.busy).toBe(false));
      await settled(before[1]);
      expect(inSection("unstaged")).toEqual(before);
    });

    it("a key held down acts once", async () => {
      const { container } = render(Changes);
      const before = inSection("unstaged");
      await start(container, before[1]);
      await fireEvent.keyDown(document.activeElement!, { key: " ", repeat: true });
      await changes.refresh();
      expect(inSection("unstaged")).toEqual(before);
    });

    it("a file staged by another program does not hand its focus on", async () => {
      const { container } = render(Changes);
      const before = inSection("unstaged");
      await start(container, before[2]);
      await stagePaths([before[3].slice("unstaged:".length)]);
      await changes.refresh();
      await settled(before[2]);
    });
  });

  it("ArrowDown moves the selection to the next row", async () => {
    const { getByRole } = render(Changes);
    const first = getByRole("button", { name: /L_HeroLevel\.umap/ });
    await fireEvent.click(first);
    await fireEvent.keyDown(first, { key: "ArrowDown" });
    await waitFor(() =>
      expect(changes.selected).toEqual({
        path: "Content/Blueprints/BP_HeroDoor.uasset",
        side: "staged",
      }),
    );
  });

  it("PageDown and PageUp move by one screen", async () => {
    const { container, getByText } = render(Changes);
    await waitFor(() => expect(getByText("Staged · 2")).toBeTruthy());
    const first = changes.rows()[0];
    changes.select(first);
    const button = container.querySelector<HTMLElement>(`[data-key="${first.side}:${first.path}"] [data-row-button]`)!;
    await fireEvent.keyDown(button, { key: "PageDown" });
    expect(changes.selected).toMatchObject(changes.rows().at(-1)!);
    await waitFor(() => expect(document.activeElement?.matches("[data-row-button]")).toBe(true));
    await fireEvent.keyDown(document.activeElement!, { key: "PageUp" });
    expect(changes.selected).toMatchObject(first);
  });

  it("the commit button names the staged count and branch", async () => {
    const { getByRole } = render(Changes);
    await waitFor(() =>
      expect(getByRole("button", { name: "Commit 2 files to feature/hero-level" })).toBeTruthy(),
    );
  });

  it("shows the Lockable chip and the theirs lock from the mock", async () => {
    const { getAllByText, getByText } = render(Changes);
    await waitFor(() => expect(getAllByText("Lockable").length).toBeGreaterThan(0));
    expect(getByText(/Sara · 2h/)).toBeTruthy();
  });

  it("discard asks for confirmation naming the file, Cancel focused", async () => {
    const { getByRole, container } = render(Changes);
    await fireEvent.click(getByRole("button", { name: /DefaultEngine\.ini/ }));
    await waitFor(() => expect(getByRole("button", { name: "Discard…" })).toBeTruthy());
    await fireEvent.click(getByRole("button", { name: "Discard…" }));
    const dialog = await waitFor(() => {
      const open = container.querySelector("dialog[open]");
      expect(open).not.toBeNull();
      return open;
    });
    expect(dialog?.textContent).toContain("Config/DefaultEngine.ini");
    expect(document.activeElement?.textContent?.trim()).toBe("Cancel");
  });

  it("shows a persistent banner when lockability is unavailable", async () => {
    changes.accept({
      ...changes.view!,
      lockability: { state: "unavailable", kind: "attributes_overridden", message: "info/attributes overrides lockable attributes" },
    });
    const { getByRole } = render(Changes);
    const banner = getByRole("alert");
    expect(banner.textContent).toContain(
      "Protected-file rules unavailable: info/attributes overrides lockable attributes. Lockable files can't be detected; commits of binary assets are not protected.",
    );
  });
});

describe("Changes screen while the first status loads", () => {
  it("shows a busy state, not a clean tree, until the status arrives", async () => {
    resetMock();
    changes.filter = "";
    const release = holdMock("get_status");
    await repo.open(MOCK_ROOT);
    const { queryByText, container, getByText } = render(Changes);
    expect(queryByText("Working tree clean")).toBeNull();
    expect(queryByText(/Changes · 0/)).toBeNull();
    expect(container.querySelector("[aria-busy='true']")).not.toBeNull();
    expect(getByText("Reading status…")).toBeTruthy();
    release();
    await waitFor(() => expect(getByText("Changes · 5")).toBeTruthy());
    expect(queryByText("Reading status…")).toBeNull();
  });
});

describe("The filter field", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("has a button that clears it and leaves the cursor there", async () => {
    const { getByLabelText, queryByRole } = render(Changes);
    const filter = getByLabelText("Filter files") as HTMLInputElement;
    const clear = () => queryByRole("button", { name: "Clear the filter" });
    expect(clear()).toBeNull();
    await fireEvent.input(filter, { target: { value: "Hero" } });
    await fireEvent.click(clear()!);
    expect(filter.value).toBe("");
    expect(document.activeElement).toBe(filter);
    expect(clear()).toBeNull();
  });

  it("Esc clears it, and Esc again goes to the list", async () => {
    const { getByLabelText } = render(Changes);
    const filter = getByLabelText("Filter files") as HTMLInputElement;
    filter.focus();
    await fireEvent.input(filter, { target: { value: "Hero" } });
    await fireEvent.keyDown(filter, { key: "Escape" });
    expect(filter.value).toBe("");
    expect(document.activeElement).toBe(filter);
    await fireEvent.keyDown(filter, { key: "Escape" });
    await waitFor(() => expect(document.activeElement?.closest("[data-key]")).toBeTruthy());
  });
});

describe("Changes list keys outside rows", () => {
  beforeEach(async () => {
    resetMock();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("arrows on Stage all do not move the selection, Enter is left to the button", async () => {
    const { getByRole } = render(Changes);
    changes.select({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    const stageAll = getByRole("button", { name: "Stage all" });
    stageAll.focus();
    await fireEvent.keyDown(stageAll, { key: "ArrowDown" });
    expect(changes.selected).toEqual({ path: "Config/DefaultEngine.ini", side: "unstaged" });
    // fireEvent returns false when the handler called preventDefault.
    expect(await fireEvent.keyDown(stageAll, { key: "Enter" })).toBe(true);
  });
});

describe("Changes screen when the first status fails", () => {
  it("shows the error in place with Try again instead of a skeleton forever", async () => {
    resetMock();
    changes.filter = "";
    const { failMock } = await import("../lib/mock");
    failMock("get_status", { kind: "gix", message: "index file is corrupt" });
    await repo.open(MOCK_ROOT);
    await waitFor(() => expect(changes.error).toBe("index file is corrupt"));
    const { getByRole, getByText, container } = render(Changes);
    expect(getByText("index file is corrupt")).toBeTruthy();
    expect(container.querySelector("[aria-busy='true']")).toBeNull();
    await fireEvent.click(getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(getByText("Changes · 5")).toBeTruthy());
    expect(changes.error).toBeNull();
  });
});

describe("Changes screen under watcher churn", () => {
  beforeEach(async () => {
    resetMock();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  it("renders a slow status even while refreshes keep being requested", async () => {
    const { mockClean } = await import("../lib/mock");
    const { getByText, queryByText } = render(Changes);
    await waitFor(() => expect(getByText("Changes · 5")).toBeTruthy());
    mockClean();
    const tick = () => new Promise<void>((r) => setTimeout(r, 0));
    // Each status takes longer than the watcher cadence.
    let release = holdMock("get_status");
    void changes.refresh();
    for (let i = 0; i < 4; i++) {
      await tick();
      const next = holdMock("get_status");
      void changes.refresh();
      release();
      release = next;
    }
    await waitFor(() => expect(getByText("No changes")).toBeTruthy());
    expect(queryByText("Changes · 5")).toBeNull();
    release();
  });
});

describe("Changes screen without a default branch", () => {
  beforeEach(async () => {
    const { MOCK_TOOLS_ROOT } = await import("../lib/mock");
    resetMock();
    changes.filter = "";
    await repo.open(MOCK_TOOLS_ROOT);
    await changes.refresh();
  });

  it("explains a missing origin/HEAD in a neutral banner and detects it on request", async () => {
    const { mockCalls } = await import("../lib/mock");
    const { getByRole, queryByRole } = render(Changes);
    expect(queryByRole("alert")).toBeNull();
    const banner = getByRole("status", { name: "Protected-file rules" });
    expect(banner.textContent).toContain("default branch");
    await fireEvent.click(getByRole("button", { name: "Detect default branch" }));
    await waitFor(() => expect(queryByRole("status", { name: "Protected-file rules" })).toBeNull());
    expect(mockCalls.some((c) => c.command === "detect_default_branch")).toBe(true);
    expect(repo.summary?.defaultBranch).toBe("origin/main");
  });

  it("offers no detection when the repository has no remote", () => {
    repo.summary = { ...repo.summary!, remote: null };
    const { getByRole, queryByRole } = render(Changes);
    expect(getByRole("status", { name: "Protected-file rules" }).textContent).toContain("no remote");
    expect(queryByRole("button", { name: "Detect default branch" })).toBeNull();
  });
});

describe("Changes screen with no repository open", () => {
  it("lists the recent repositories next to Open repository", async () => {
    resetMock();
    repo.close();
    await repo.loadRecents();
    const { getByRole, queryByRole } = render(Changes);
    expect(getByRole("button", { name: "Open folder…" })).toBeTruthy();
    const recent = getByRole("button", { name: /ShafaqTools/ });
    // A folder that no longer exists is not offered.
    expect(queryByRole("button", { name: /PrototypeVR/ })).toBeNull();
    await fireEvent.click(recent);
    await waitFor(() => expect(repo.summary?.name).toBe("ShafaqTools"));
  });
});

describe("A staged file that may hold passwords", () => {
  beforeEach(async () => {
    resetMock();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    mockAddFile(".env");
    await changes.refresh();
  });

  it("is named before the commit, and can be taken out again", async () => {
    const view = render(Changes);
    expect(view.queryByText(/looks like a file with passwords/)).toBeNull();
    await changes.stage([".env"]);
    await waitFor(() => expect(view.getByText(/looks like a file with passwords/)).toBeTruthy());
    const note = view.getByRole("note", { name: "Password in .env?" });
    await fireEvent.click(within(note).getByRole("button", { name: "Unstage" }));
    await waitFor(() => expect(view.queryByRole("note", { name: "Password in .env?" })).toBeNull());
  });

  it("is quiet after It is fine, until the staged content changes", async () => {
    const view = render(Changes);
    await changes.stage([".env"]);
    const note = await waitFor(() => view.getByRole("note", { name: "Password in .env?" }));
    await fireEvent.click(within(note).getByRole("button", { name: "It is fine" }));
    await changes.refresh();
    expect(view.queryByRole("note", { name: "Password in .env?" })).toBeNull();
    mockEditFile(".env", { index: true });
    await changes.refresh();
    await waitFor(() => expect(view.getByRole("note", { name: "Password in .env?" })).toBeTruthy());
  });
});
