import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, expect, it } from "vitest";
import { MOCK_ROOT, mockCalls, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Changes from "./Changes.svelte";

const sent = () => mockCalls.filter((c) => c.command === "change_lines").map((c) => c.args);

beforeEach(async () => {
  resetMock();
  toasts.clear();
  changes.filter = "";
  await repo.open(MOCK_ROOT);
  await changes.refresh();
});

/** A changed text file of the mock with its diff on screen. */
async function openText() {
  const view = render(Changes);
  for (const { path } of changes.unstaged.filter((e) => e.unstaged === "M" && !e.conflicted)) {
    changes.select({ path, side: "unstaged" });
    await waitFor(() => expect(changes.diff?.path).toBe(path));
    if (changes.diff?.kind.type === "text") return { view, path };
  }
  throw new Error("no changed text file");
}

it("asks before a block is discarded, and offers Undo", async () => {
  const { view, path } = await openText();
  await fireEvent.click((await view.findAllByRole("button", { name: "Discard block…" }))[0]);
  expect(sent()).toHaveLength(0);
  await fireEvent.click(view.getByRole("button", { name: "Discard block" }));
  await waitFor(() => expect(sent()).toHaveLength(1));
  expect(sent()[0]).toMatchObject({ path, to: "discard" });
  await waitFor(() => expect(toasts.items.some((t) => /^Discarded \d+ lines?\.$/.test(t.message))).toBe(true));
});

it("stages a block at once, and nothing for a new file", async () => {
  const { view, path } = await openText();
  await fireEvent.click((await view.findAllByRole("button", { name: "Stage block" }))[0]);
  await waitFor(() => expect(sent()[0]).toMatchObject({ path, to: "stage" }));
  const fresh = changes.unstaged.find((e) => e.unstaged === "?")!;
  changes.select({ path: fresh.path, side: "unstaged" });
  await waitFor(() => expect(changes.diff?.path).toBe(fresh.path));
  expect(view.queryByRole("button", { name: "Stage block" })).toBeNull();
});
