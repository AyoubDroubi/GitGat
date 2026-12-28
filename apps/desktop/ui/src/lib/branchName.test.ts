import { expect, it } from "vitest";
import { branchNameOf } from "./branchName";

it.each([
  ["feature/hero door", "feature/hero-door"],
  ["  fix  ", "fix"],
  ["a//b/", "a/b"],
  ["-x", "x"],
  ["what? [draft]", "what-draft-"],
  ["v1..2", "v1.2"],
  ["notes.lock", "notes"],
  [".hidden/x", "hidden/x"],
  ["ميزة/باب البطل", "ميزة/باب-البطل"],
  ["???", ""],
])("%s becomes %s", (typed, name) => {
  expect(branchNameOf(typed)).toBe(name);
});
