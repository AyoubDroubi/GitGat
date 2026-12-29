import { describe, expect, it } from "vitest";
import { changedWords, findIn } from "./words";

const marked = (before: string, after: string) => {
  const found = changedWords(before, after);
  return found && [found.before, found.after].map((side) => side.filter((p) => p.changed).map((p) => p.text));
};

describe("changedWords", () => {
  it("marks only the words that differ", () => {
    expect(marked("bUseLumen=False", "bUseLumen=True")).toEqual([["False"], ["True"]]);
    expect(marked("speed = 10;", "speed = 10; // slow")).toEqual([[], [" // slow"]]);
    expect(marked("مرحبا يا أحمد", "مرحبا يا سارة")).toEqual([["أحمد"], ["سارة"]]);
  });

  it("keeps the whole text of both lines", () => {
    const found = changedWords("a  b\tc", "a b\tc")!;
    expect(found.before.map((p) => p.text).join("")).toBe("a  b\tc");
    expect(found.after.map((p) => p.text).join("")).toBe("a b\tc");
  });

  it("marks nothing in lines without much in common, equal, empty or very long ones", () => {
    expect(changedWords("return result;", "if (x) {")).toBeNull();
    expect(changedWords("same", "same")).toBeNull();
    expect(changedWords("", "new")).toBeNull();
    expect(changedWords("a ".repeat(500), "a ".repeat(501))).toBeNull();
  });
});

describe("findIn", () => {
  it("finds every place in any case, and takes signs as they are", () => {
    expect(findIn(["Hero hero", "none", "a HERO"], "hero")).toEqual([
      { line: 0, at: 0 },
      { line: 0, at: 5 },
      { line: 2, at: 2 },
    ]);
    expect(findIn(["a.b", "axb"], "a.b")).toEqual([{ line: 0, at: 0 }]);
    expect(findIn(["x"], "")).toEqual([]);
  });
});
