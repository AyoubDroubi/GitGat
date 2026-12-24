import { describe, expect, it } from "vitest";
import { friendlyMessage, leftOverAdvice, messageParts } from "./messages";
import type { AffectedFile, FileState } from "./types";

describe("busy messages name the running operation (R13)", () => {
  it.each([
    ["A branch switch is in progress", "A branch switch is in progress"],
    ["A pull is updating the working tree", "A pull is updating the working tree"],
    ["A commit is in progress", "A commit is in progress"],
    ["Another sync is running", "Another sync is running"],
    ["Files are being staged or unstaged", "Files are being staged or unstaged"],
    ["Changes are being discarded", "Changes are being discarded"],
  ])("%s", (backend, shown) => {
    expect(friendlyMessage({ kind: "busy", message: backend })).toBe(shown);
  });

  it("an operation of another program keeps the backend's text, which names it", () => {
    const message = "Another Barrage program, such as the barrage command line, is syncing this repository.";
    expect(friendlyMessage({ kind: "busy_elsewhere", message })).toBe(message);
  });
});

describe("messages for failures that need a next step", () => {
  it("say what to do, after the names the backend gives", () => {
    const shown = friendlyMessage({
      kind: "files_in_use",
      message: "the pull stopped half way: git could not replace `a.uasset`, probably open in another program.",
      files: [{ path: "a.uasset", state: "previous", isNew: false }],
    });
    expect(shown).toBe(
      "The pull stopped half way: git could not replace `a.uasset`, probably open in another program. " +
        "Close the program that has the files open first. Restore 1 left-over file. Changes shows these files.",
    );
    const next = (kind: string) => friendlyMessage({ kind, message: "`x` is so" });
    expect(next("partly_updated")).toBe("`x` is so. Look at the files in Changes first.");
    expect(next("conflicts")).toMatch(/^`x` is so\. Resolve the conflicts/);
    expect(next("no_upstream")).toMatch(/^`x` is so\. Publish the branch/);
    expect(next("branch_case_mismatch")).toMatch(/^`x` is so\. Windows can't keep/);
    expect(next("nested_repository")).toMatch(/^`x` is so\. Leave that folder out/);
    expect(next("detached_head")).toMatch(/Switch to a branch first/);
  });

  it("a kind this version does not know keeps the backend's text", () => {
    expect(friendlyMessage({ kind: "from_the_future", message: "`x` broke" })).toBe("`x` broke");
  });
});

describe("advice about files a switch or pull left", () => {
  const file = (state: FileState, isNew = false): AffectedFile => ({ path: "a", state, isNew });

  it("restores what git has, and has new files deleted by hand", () => {
    expect(leftOverAdvice([file("previous"), file("incoming"), file("missing"), file("incoming", true)])).toEqual([
      "Restore 3 left-over files.",
      "Delete 1 new left-over file in the folder yourself.",
    ]);
  });

  it("never advises giving up a file of unknown content, new or not", () => {
    const steps = leftOverAdvice([file("unknown"), file("unknown", true)]);
    expect(steps).toEqual(["2 files may hold somebody's own work: look at each before you change it."]);
    for (const kind of ["files_in_use", "partly_updated"]) {
      const shown = friendlyMessage({ kind, message: "x", files: [file("unknown")] });
      expect(shown).toContain("look at it before you change it");
      expect(shown).not.toMatch(/discard|delete|restore/i);
    }
  });

  it("a file that is only in use: close the program and try again", () => {
    expect(friendlyMessage({ kind: "files_in_use", message: "x", files: [file("inUse")] })).toBe(
      "X. Close the program that has the files open, then try again.",
    );
  });
});

describe("messageParts", () => {
  it("does not repeat a list it has shown", () => {
    const parts = messageParts("no `a`, `b`, `c`, open. Left: `a`, `b`, `c`. End");
    expect(parts.filter((p) => p.t === "files")).toHaveLength(1);
    expect(parts.map((p) => (p.t === "text" ? p.text : "#")).join("")).toBe("no #open. Left: the same files. End");
  });

  it("keeps one or two names in the sentence", () => {
    expect(messageParts("`side` holds `a`, `b` now")).toEqual([
      { t: "name", name: "side" },
      { t: "text", text: " holds " },
      { t: "name", name: "a" },
      { t: "text", text: ", " },
      { t: "name", name: "b" },
      { t: "text", text: " now" },
    ]);
  });

  it("makes a list of more, without the punctuation that followed it", () => {
    expect(messageParts("could not replace `a, b`, `c`, `d` and 4 more: probably open")).toEqual([
      { t: "text", text: "could not replace " },
      { t: "files", names: ["a, b", "c", "d"], more: 4 },
      { t: "text", text: "probably open" },
    ]);
  });

  it("leaves text without names alone", () => {
    expect(messageParts("a lone ` is kept")).toEqual([{ t: "text", text: "a lone ` is kept" }]);
  });
});
