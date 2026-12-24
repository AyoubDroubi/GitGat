import { describe, expect, it } from "vitest";
import { friendlyMessage, messageParts } from "./messages";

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
    });
    expect(shown).toBe(
      "The pull stopped half way: git could not replace `a.uasset`, probably open in another program. " +
        "Close that program. Then in Changes discard those files, and delete the ones among them that are shown as new.",
    );
    const next = (kind: string) => friendlyMessage({ kind, message: "`x` is so" });
    expect(next("partly_updated")).toMatch(/^`x` is so\. To finish, in Changes discard .* Then pull again\.$/);
    expect(next("no_upstream")).toMatch(/^`x` is so\. Publish the branch/);
    expect(next("branch_case_mismatch")).toMatch(/^`x` is so\. Windows can't keep/);
    expect(next("nested_repository")).toMatch(/^`x` is so\. Leave that folder out/);
    expect(next("detached_head")).toMatch(/Switch to a branch first/);
  });

  it("a kind this version does not know keeps the backend's text", () => {
    expect(friendlyMessage({ kind: "from_the_future", message: "`x` broke" })).toBe("`x` broke");
  });
});

describe("messageParts", () => {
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
