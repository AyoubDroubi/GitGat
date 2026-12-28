import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, mockAddFile, mockCalls, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Toast from "../lib/components/Toast.svelte";
import Changes from "./Changes.svelte";
import Repositories from "./Repositories.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command);
/** The second click of a double click, after the row under the pointer has changed. */
async function second(on: Element) {
  await fireEvent.click(on, { detail: 2 });
  // What it starts, if it starts something, is sent a little later.
  await new Promise((done) => setTimeout(done, 20));
}

beforeEach(async () => {
  resetMock();
  toasts.clear();
  changes.filter = "";
  await repo.open(MOCK_ROOT);
  await changes.refresh();
});

describe("the second click of a double click", () => {
  it("does not stage the next file, nor take everything out again", async () => {
    const view = render(Changes);
    await waitFor(() => expect(view.getByText("Changes · 5")).toBeTruthy());
    const box = view.container.querySelector<HTMLInputElement>('[data-key^="unstaged:"] input[type="checkbox"]:enabled')!;
    mockCalls.length = 0;
    await second(box);
    await second(view.getByRole("button", { name: "Stage all" }));
    expect([...sent("stage_paths"), ...sent("stage_all"), ...sent("unstage_paths")]).toEqual([]);
    await fireEvent.click(box, { detail: 1 });
    await waitFor(() => expect(sent("stage_paths")).toHaveLength(1));
  });

  it("does not silence the warning about the next file", async () => {
    mockAddFile(".env");
    await changes.refresh();
    const view = render(Changes);
    await changes.stage([".env"]);
    const note = await waitFor(() => view.getByRole("note", { name: "Password in .env?" }));
    await second(within(note).getByRole("button", { name: "It is fine" }));
    await second(within(note).getByRole("button", { name: "Unstage" }));
    expect(view.getByRole("note", { name: "Password in .env?" })).toBeTruthy();
  });

  it("does not forget the next repository", async () => {
    await repo.loadRecents();
    const view = render(Repositories);
    const before = repo.recents.length;
    await second(view.getAllByRole("button", { name: "Remove from recents" })[0]);
    expect(sent("remove_recent")).toEqual([]);
    expect(repo.recents).toHaveLength(before);
  });

  it("does not close the message below", async () => {
    toasts.error({ kind: "process", message: "Not read yet" });
    const view = render(Toast);
    await second(view.getByRole("button", { name: "Close" }));
    expect(view.getByText("Not read yet")).toBeTruthy();
  });
});

describe("what Discard says", () => {
  it("names the staged version, which is what comes back", async () => {
    const again = changes.staged.find((e) => !e.unstaged)!.path;
    changes.view = {
      ...changes.view!,
      entries: changes.view!.entries.map((e) => (e.path === again ? { ...e, unstaged: "M" as const } : e)),
    };
    const view = render(Changes);
    const both = changes.unstaged.find((e) => e.staged && !e.conflicted);
    const plain = changes.unstaged.find((e) => !e.staged && !e.conflicted && e.unstaged !== "?" && !changes.leftOver.has(e.path))!;
    const row = (path: string) => view.container.querySelector<HTMLElement>(`[data-key="unstaged:${path}"] [data-row-button]`)!;
    const text = () => view.container.querySelector("dialog.confirm[open], dialog[open]")!.textContent!.replace(/\s+/g, " ");
    await fireEvent.click(row(both!.path));
    await fireEvent.click(view.getByRole("button", { name: "Discard…" }));
    await waitFor(() => expect(text()).toContain("Your edits are replaced by the version you staged. Undo brings them back."));
    await fireEvent.click(view.getByRole("button", { name: "Cancel" }));
    await fireEvent.click(row(plain.path));
    await fireEvent.click(view.getByRole("button", { name: "Discard…" }));
    await waitFor(() => expect(text()).toContain("replaced by the last committed version"));
  });
});
