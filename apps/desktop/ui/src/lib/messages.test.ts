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

  it("says to close the program when a restore met a file in use", () => {
    const message = "git could not restore `a.uasset`, probably open in another program";
    expect(friendlyMessage({ kind: "files_in_use", message })).toBe(
      "Git could not restore `a.uasset`, probably open in another program. Close that program, then try again.",
    );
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
      message: "the pull stopped half way. git could not replace or remove `a.uasset`, probably open in another program.",
      files: [{ path: "a.uasset", state: "previous", isNew: false }],
    });
    expect(shown).toBe(
      "The pull stopped half way. Probably open in another program: `a.uasset`. " +
        "Close that program, then restore the file in Changes.",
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
      expect(shown).toContain("Look at it in Changes before you change it");
      expect(shown).not.toMatch(/discard|delete|restore/i);
    }
  });

  it("a file that is only in use: close the program and try again", () => {
    expect(friendlyMessage({ kind: "files_in_use", message: "x", files: [file("inUse")] })).toBe(
      "X. Probably open in another program: `a`. Close that program, then try again.",
    );
  });
});

describe("a switch or pull that stopped", () => {
  const named = (path: string, state: FileState, isNew = false): AffectedFile => ({ path, state, isNew });
  const state = "`main` is checked out now, but not every file is in place.";

  it("says what happened, names each file once, and gives one next step", () => {
    const shown = friendlyMessage({
      kind: "files_in_use",
      message:
        `${state} git could not replace or remove \`BP_Door.uasset\`, probably open in another program.` +
        " Not your changes, but left by it: `BP_Door.uasset`. Committing them would undo or repeat somebody's work.",
      files: [named("BP_Door.uasset", "previous")],
    });
    expect(shown).toBe(
      `${state} Probably open in another program: \`BP_Door.uasset\`. Close that program, then restore the file in Changes.`,
    );
  });

  it("names three files at most and counts the rest", () => {
    const files = ["a", "b", "c", "d", "e"].map((p) => named(p, "previous"));
    const shown = friendlyMessage({
      kind: "files_in_use",
      message: `${state} git could not replace or remove \`a\`, \`b\`, \`c\`, \`d\` and 1 more, probably open in another program.`,
      files,
    });
    expect(shown).toContain("program: `a`, `b`, `c` and 2 more. Close that program, then restore the 5 files in Changes.");
  });

  it("names the file that is held, not those left, when they differ", () => {
    const shown = friendlyMessage({
      kind: "files_in_use",
      message: `${state} git could not replace or remove \`held\`, probably open in another program. Not your changes, but left by it: \`new\`.`,
      files: [named("new", "incoming", true), named("held", "inUse")],
    });
    expect(shown).toContain("program: `held`. Close that program, then put the file in order in Changes.");
    expect(shown).not.toContain("`new`");
  });

  it("keeps git's own reason when no file is held", () => {
    const shown = friendlyMessage({
      kind: "partly_updated",
      message: `${state} git said: No space left on device Not your changes, but left by it: \`a\`.`,
      files: [named("a", "previous")],
    });
    expect(shown).toBe(`${state} git said: No space left on device. Not in place: \`a\`. Restore the file in Changes.`);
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

describe("messages about commits on both sides", () => {
  const say = (kind: string) => friendlyMessage({ kind, message: "git's own text" });

  it("names a way that exists", () => {
    // Shown when the Combine dialog has nothing to show.
    expect(say("diverged")).toBe(
      "You and the server both have new commits, and Gate could not look at how to join them. Run `git pull --no-rebase` in a terminal, in this folder.",
    );
    expect(say("rejected_non_fast_forward")).toBe("The server has new commits. Pull first, then push again.");
    expect(say("not_fully_merged")).toBe(
      "This branch has commits that are not merged yet, so Gate keeps it: deleting it could lose them.",
    );
  });
});
