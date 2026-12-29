import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, mockAddFile, mockCalls, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { view } from "../lib/view.svelte";
import Changes from "./Changes.svelte";

const ACTORS = ["A/BC/11XX", "D/EF/22YY"].map((n) => `Content/__ExternalActors__/Maps/L_HeroLevel/${n}.uasset`);
const shown = () =>
  [...document.querySelectorAll<HTMLElement>("[data-folder], [data-name], .section-label")].map((e) =>
    e.dataset.folder ? `${e.getAttribute("aria-expanded") === "true" ? "-" : "+"} ${e.querySelector("bdi")!.textContent}` : e.textContent!.trim(),
  );
const fold = (key: string) => document.querySelector<HTMLElement>(`[data-folder="folder:${key}"]`)!;
const press = (key: string, more = {}) => fireEvent.keyDown(document.activeElement!, { key, ...more });
const focused = () => (document.activeElement as HTMLElement).dataset.folder ?? document.activeElement!.querySelector("[data-name]")?.textContent;
const staged = () => mockCalls.filter((c) => c.command === "stage_all").map((c) => c.args);

describe("Changes grouped by folder", () => {
  beforeEach(async () => {
    resetMock();
    view.reset();
    changes.filter = "";
    await repo.open(MOCK_ROOT);
    ACTORS.forEach(mockAddFile);
    await changes.refresh();
    mockCalls.length = 0;
  });

  it("is a box over the list that stays as it was left", async () => {
    const { getByLabelText } = render(Changes);
    expect(shown()).not.toContain("- Config");
    await fireEvent.click(getByLabelText("Group by folder"));
    expect(view.folders).toBe(true);
    expect(JSON.parse(localStorage.getItem("barrage-gate.view")!).folders).toBe(true);
    expect(shown()).toEqual([
      "Staged · 2",
      "- Content/Blueprints",
      "BP_HeroDoor.uasset",
      "- Content/Maps",
      "L_HeroLevel.umap",
      "Changes · 7",
      "- Config",
      "DefaultEngine.ini",
      "- Content/Blueprints/AI",
      "BP_Enemy_Archer.uasset",
      "- Content/Maps",
      "+ Actors of L_HeroLevel",
      "- Content/Materials",
      "M_Stone.uasset",
      "- Docs",
      "OldIntro.txt",
      "- Docs/Levels",
      "مستوى_الكهف.md",
    ]);
  });

  it("the keys go through folders and files, and fold them", async () => {
    view.folders = true;
    render(Changes);
    fold("unstaged:Config/").focus();
    await press("ArrowDown");
    await waitFor(() => expect(focused()).toBe("DefaultEngine.ini"));
    expect(changes.selected?.path).toBe("Config/DefaultEngine.ini");
    await press("ArrowLeft");
    await waitFor(() => expect(focused()).toBe("folder:unstaged:Config/"));
    await press("ArrowLeft");
    expect(shown()).toContain("+ Config");
    expect(shown()).not.toContain("DefaultEngine.ini");
    await press("ArrowDown");
    await waitFor(() => expect(focused()).toBe("folder:unstaged:Content/Blueprints/AI/"));
    await press("ArrowUp");
    await waitFor(() => expect(focused()).toBe("folder:unstaged:Config/"));
    await press("ArrowRight");
    expect(shown()).toContain("DefaultEngine.ini");
    await press("End");
    await waitFor(() => expect(focused()).toBe("مستوى_الكهف.md"));
  });

  it("Space stages what is in the folder, without what is locked, and stays near", async () => {
    view.folders = true;
    const { getByRole } = render(Changes);
    // Sara holds the only file in it.
    const stage = getByRole("button", { name: "Stage the folder Content/Blueprints/AI" }) as HTMLButtonElement;
    expect(stage.disabled).toBe(true);
    fold("unstaged:Content/Blueprints/AI/").focus();
    await press(" ");
    expect(staged()).toEqual([]);
    fold("unstaged:Content/Maps/").focus();
    await press(" ", { repeat: true });
    expect(staged()).toEqual([]);
    await press(" ");
    await waitFor(() => expect(staged()).toEqual([{ paths: ACTORS }]));
    await waitFor(() => expect(focused()).toBe("folder:unstaged:Content/Materials/"));
    await fireEvent.click(getByRole("button", { name: "Unstage the actors of L_HeroLevel" }));
    await waitFor(() => expect(shown()).toContain("Changes · 7"));
  });

  it("a selection with Shift takes nothing along that is folded, and the filter opens all", async () => {
    view.folders = true;
    const { getByLabelText } = render(Changes);
    changes.select({ path: "Content/Blueprints/AI/BP_Enemy_Archer.uasset", side: "unstaged" });
    changes.extend(1);
    expect(changes.several.map((e) => e.path)).toEqual([
      "Content/Blueprints/AI/BP_Enemy_Archer.uasset",
      "Content/Materials/M_Stone.uasset",
    ]);
    await fireEvent.input(getByLabelText("Filter files"), { target: { value: "22YY" } });
    expect(shown()).toEqual(["Changes · 1 of 7", "- Content/Maps", "- Actors of L_HeroLevel", "22YY.uasset"]);
  });
});
