import { describe, expect, it } from "vitest";
import { byFolder, filesIn } from "./folders";
import type { ChangeEntry } from "./types";

const file = (path: string, level: string | null = null) => ({ path, level }) as ChangeEntry;
const TOWN = "Content/Maps/L_Town.umap";
const actor = (name: string, level = TOWN) => file(`Content/__ExternalActors__/Maps/L_Town/0/4K/${name}.uasset`, level);
const said = (rows: ReturnType<typeof byFolder>) =>
  rows.map((r) => (r.t === "folder" ? `${r.open ? "-" : "+"} ${r.name} ${r.files.length}` : `${" ".repeat(r.depth)}${r.entry.path.split("/").at(-1)}`));

describe("changed files by folder", () => {
  const files = [file("Docs/b.md"), actor("7QX2"), file("README.md"), file("Docs/a.md"), file(TOWN, TOWN), file("Content/Maps/L_Town_BuiltData.uasset", TOWN), actor("9ZP4")];

  it("names every folder once, and puts the actors below their level", () => {
    expect(said(byFolder(files, (_, isActors) => !isActors))).toEqual([
      "- Top folder 1",
      " README.md",
      "- Content/Maps 4",
      " L_Town.umap",
      "+ Level actors 2",
      " L_Town_BuiltData.uasset",
      "- Docs 2",
      " b.md",
      " a.md",
    ]);
  });

  it("a closed folder still counts and holds all of it", () => {
    const rows = byFolder(files, () => false);
    expect(said(rows)).toEqual(["+ Top folder 1", "+ Content/Maps 4", "+ Docs 2"]);
    expect(filesIn(rows)).toEqual([]);
    expect(filesIn(byFolder(files, () => true))).toHaveLength(files.length);
  });

  it("names the level when that has no change itself", () => {
    expect(said(byFolder([actor("7QX2")], () => true))).toEqual(["- Content/Maps 1", "- Actors of L_Town 1", "  7QX2.uasset"]);
  });
});
