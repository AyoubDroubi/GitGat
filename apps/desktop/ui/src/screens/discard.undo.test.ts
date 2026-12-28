import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import Toast from "../lib/components/Toast.svelte";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, answerMock, failMock, mockCalls, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Changes from "./Changes.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command);
const edited = () => changes.unstaged.filter((e) => e.unstaged !== "?" && !e.conflicted).map((e) => e.path);
const messages = () => toasts.items.map((t) => t.message);

beforeEach(async () => {
  resetMock();
  toasts.clear();
  changes.filter = "";
  await repo.open(MOCK_ROOT);
  await changes.refresh();
});

describe("Discard with Undo", () => {
  it("brings the files back, and says so before and after", async () => {
    const view = render(Changes);
    const messagesShown = render(Toast);
    const [path] = edited();
    await waitFor(() => expect(view.container.querySelector(`[data-key="unstaged:${path}"]`)).toBeTruthy());
    await fireEvent.click(view.container.querySelector(`[data-key="unstaged:${path}"] [data-row-button]`)!);
    await fireEvent.click(view.getByRole("button", { name: "Discard…" }));
    const dialog = within(view.container.querySelector<HTMLElement>("dialog[open]")!);
    expect(dialog.getByText(/Undo brings them back/)).toBeTruthy();
    expect(dialog.queryByText(/can't be undone/)).toBeNull();
    await fireEvent.click(dialog.getByRole("button", { name: "Discard file" }));
    const undo = await messagesShown.findByRole("button", { name: "Undo" });
    expect(messages()).toEqual(["Discarded 1 file."]);
    // The message comes before the list is read again.
    await waitFor(() => expect(edited()).not.toContain(path));
    await fireEvent.click(undo);
    await waitFor(() => expect(edited()).toContain(path));
    expect(messages()).toEqual([]);
    expect(sent("undo_discard")).toHaveLength(1);
  });

  it("offers only the latest one, and only in its repository", async () => {
    const [a, b] = edited();
    await changes.discard([a]);
    await changes.discard([b]);
    expect(toasts.items.filter((t) => t.action)).toHaveLength(1);
    await repo.open(MOCK_TOOLS_ROOT);
    expect(toasts.items.filter((t) => t.action)).toHaveLength(0);
  });

  it("only tells about a discard that ends after another repository was opened", async () => {
    const [path] = edited();
    const answer = answerMock("discard_paths");
    const discarding = changes.discard([path]);
    await waitFor(() => expect(sent("discard_paths")).toHaveLength(1));
    await repo.open(MOCK_TOOLS_ROOT);
    answer({ discarded: { id: "1", files: 1 }, failed: null });
    await discarding;
    expect(toasts.items.filter((t) => t.action)).toEqual([]);
    expect(messages().join()).toMatch(/: Discarded 1 file\./);
  });

  it("names how many it left because they changed since", async () => {
    const paths = edited().slice(0, 2);
    await changes.discard(paths);
    answerMock("undo_discard")([paths[0]]);
    toasts.items.find((t) => t.action)!.action!.run();
    await waitFor(() => expect(messages()).toEqual(["Left 1 file as it is: it changed after the discard."]));
  });

  it("offers Undo for the files that went, beside the error about the rest", async () => {
    const paths = edited().slice(0, 2);
    answerMock("discard_paths")({
      discarded: { id: "1", files: 1 },
      failed: { kind: "files_in_use", message: "git could not restore `x`" },
    });
    await changes.discard(paths);
    expect(toasts.items.map((t) => [t.tone, !!t.action])).toEqual([
      ["error", false],
      ["success", true],
    ]);
    expect(messages()[1]).toBe("Discarded 1 file.");
  });

  it("can be tried again when a program held a file", async () => {
    const [path] = edited();
    await changes.discard([path]);
    failMock("undo_discard", { kind: "files_in_use", message: "could not bring back `x`" });
    toasts.items.find((t) => t.action)!.action!.run();
    await waitFor(() => expect(toasts.items.some((t) => t.tone === "error")).toBe(true));
    const again = toasts.items.find((t) => t.action)!;
    expect(again.message).toBe("Some files are still discarded.");
    again.action!.run();
    await waitFor(() => expect(edited()).toContain(path));
  });
});
