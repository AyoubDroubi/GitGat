import { describe, expect, it } from "vitest";
import { openItem } from "./outside";

describe("Open", () => {
  it("is offered for text, pictures and the standard files, whatever their case", () => {
    for (const path of ["Docs/a.TXT", ".gitignore", "Source/.gitattributes", ".editorconfig", "LICENSE", ".github/CODEOWNERS"])
      expect(openItem(path), path).toBeTruthy();
  });

  it("is not offered for a file that only looks like one", () => {
    for (const path of ["Setup.exe", "LICENSE.exe", "gitignore", "LICENSE/run", "Makefile", "a.gitignore"])
      expect(openItem(path), path).toBeFalsy();
  });
});
