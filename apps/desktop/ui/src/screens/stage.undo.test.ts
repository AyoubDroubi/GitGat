import { waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, answerMock, mockCalls, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";

const FILE = "Config/DefaultEngine.ini";
const id = (c: string) => `100644 ${c.repeat(40)}`;
const replaced = [{ path: FILE, before: id("a"), now: id("b") }];
const offers = () => toasts.items.filter((t) => t.action).map((t) => t.message);
const press = (message: string) => toasts.items.find((t) => t.message === message)!.action!.run();

beforeEach(async () => {
  resetMock();
  toasts.clear();
  await repo.open(MOCK_ROOT);
  await changes.refresh();
});

describe("staging a file again", () => {
  it("offers the staged version that it replaced", async () => {
    answerMock("stage_paths")(replaced);
    await changes.stage([FILE]);
    expect(offers()).toEqual(["Replaced the staged version of 1 file."]);
    press(offers()[0]);
    await waitFor(() => expect(mockCalls.filter((c) => c.command === "undo_stage")).toHaveLength(1));
    expect(mockCalls.find((c) => c.command === "undo_stage")!.args.files).toEqual(replaced);
    expect(offers()).toEqual([]);
  });

  it("says nothing when no staged version was replaced", async () => {
    await changes.stage([FILE]);
    expect(toasts.items).toEqual([]);
  });

  it("does so for Stage all, and says what it left", async () => {
    const two = [...replaced, { path: "b.txt", before: id("c"), now: null }];
    answerMock("stage_all")({ conflicts: [], nested: [], leftOver: [], replaced: two });
    await changes.stageAll(changes.unstaged);
    answerMock("undo_stage")(["b.txt"]);
    press("Replaced the staged version of 2 files.");
    await waitFor(() =>
      expect(toasts.items.map((t) => t.message)).toContain("Left 1 file as it is: another version is staged by now."),
    );
  });

  it("does so for Unstage, when the folder holds another version", async () => {
    answerMock("unstage_paths")([{ ...replaced[0], now: id("d") }]);
    await changes.unstage([FILE]);
    expect(offers()).toEqual(["Unstaged a version that differs from the folder, in 1 file."]);
    press(offers()[0]);
    await waitFor(() => expect(mockCalls.filter((c) => c.command === "undo_stage")).toHaveLength(1));
  });

  it("leaves the Undo of a discard where it is", async () => {
    await changes.discard([changes.unstaged.find((e) => e.unstaged === "M" && !e.conflicted)!.path]);
    answerMock("stage_paths")(replaced);
    await changes.stage([FILE]);
    expect(offers()).toEqual(["Discarded 1 file.", "Replaced the staged version of 1 file."]);
  });
});
