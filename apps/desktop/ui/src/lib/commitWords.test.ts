import { describe, expect, it } from "vitest";
import { splitMessage, suggestSummary } from "./commitWords";

const files = (letter: "A" | "M" | "D", ...paths: string[]) => paths.map((path) => ({ path, staged: letter }));

describe("suggestSummary", () => {
  it("names one or two files, and counts more", () => {
    expect(suggestSummary([])).toBeNull();
    expect(suggestSummary(files("M", "Content/BP_Door.uasset"))).toBe("Update BP_Door");
    expect(suggestSummary(files("A", "a/BP_Door.uasset", "a/L_Hero.umap"))).toBe("Add BP_Door and L_Hero");
    expect(suggestSummary(files("D", "a.txt", "b.txt", "c.txt"))).toBe("Delete a and 2 more");
    expect(suggestSummary([...files("A", "a.txt"), ...files("D", ".gitignore")])).toBe("Update a and .gitignore");
  });
});

describe("splitMessage", () => {
  it("keeps the first line apart from the rest", () => {
    expect(splitMessage("one\r\n\r\ntwo\r\nthree\r\n")).toEqual({ summary: "one", description: "two\nthree" });
    expect(splitMessage("one")).toEqual({ summary: "one", description: "" });
  });
});
