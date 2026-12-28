// A commit message that is being written outlives the program.
import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Changes from "../../screens/Changes.svelte";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, failMock, holdMock, mockCalls, mockEmitClosing, resetMock } from "../mock";
import { SAVE_DRAFT_MS, drafts } from "./drafts.svelte";
import { repo } from "./repo.svelte";

const saves = () => mockCalls.filter((c) => c.command === "keep_message").length;

/** What a new start of Gate finds: nothing in memory, the database as it was. */
function restart(): void {
  repo.close();
  drafts.clear();
}

async function screen() {
  const view = render(Changes);
  const summary = (await waitFor(() => view.getByLabelText(/^Summary/))) as HTMLInputElement;
  const description = view.getByLabelText(/^Description/) as HTMLTextAreaElement;
  return { ...view, summary, description };
}

describe("The commit message", () => {
  beforeEach(async () => {
    repo.close();
    resetMock();
    await repo.open(MOCK_ROOT);
  });
  afterEach(() => vi.useRealTimers());

  it("is still there after a restart", async () => {
    const before = await screen();
    await fireEvent.input(before.summary, { target: { value: "half a message" } });
    await fireEvent.input(before.description, { target: { value: "and why" } });
    await waitFor(() => expect(saves()).toBeGreaterThan(0), { timeout: SAVE_DRAFT_MS * 6 });
    before.unmount();
    restart();
    await repo.open(MOCK_ROOT);
    const after = await screen();
    await waitFor(() => expect(after.summary.value).toBe("half a message"));
    expect(after.description.value).toBe("and why");
  });

  it("is written down once when the typing stops, not for each key", async () => {
    const { summary } = await screen();
    vi.useFakeTimers();
    for (const value of ["h", "ha", "hal", "half"]) {
      await fireEvent.input(summary, { target: { value } });
    }
    expect(saves()).toBe(0);
    await vi.advanceTimersByTimeAsync(SAVE_DRAFT_MS);
    expect(saves()).toBe(1);
  });

  it("is written down at once when the window goes away", async () => {
    const { summary } = await screen();
    await fireEvent.input(summary, { target: { value: "half" } });
    mockEmitClosing();
    // Sooner than the pause after typing: the program ends right after this.
    await waitFor(() => expect(saves()).toBe(1), { timeout: SAVE_DRAFT_MS / 2 });
  });

  it("does not come back after its commit", async () => {
    const before = await screen();
    await fireEvent.input(before.summary, { target: { value: "done" } });
    await fireEvent.submit(before.getByRole("form", { name: "Commit" }));
    await waitFor(() => expect(before.summary.value).toBe(""));
    before.unmount();
    restart();
    await repo.open(MOCK_ROOT);
    const after = await screen();
    await new Promise((r) => setTimeout(r, 20));
    expect(after.summary.value).toBe("");
  });

  it("does not replace what was typed before the old one arrived", async () => {
    const before = await screen();
    await fireEvent.input(before.summary, { target: { value: "old" } });
    await waitFor(() => expect(saves()).toBe(1), { timeout: SAVE_DRAFT_MS * 6 });
    before.unmount();
    restart();
    const release = holdMock("typed_message");
    await repo.open(MOCK_ROOT);
    const after = await screen();
    await fireEvent.input(after.summary, { target: { value: "new" } });
    release();
    await new Promise((r) => setTimeout(r, 20));
    expect(after.summary.value).toBe("new");
  });

  it("belongs to its repository", async () => {
    const before = await screen();
    await fireEvent.input(before.summary, { target: { value: "for the game" } });
    await waitFor(() => expect(saves()).toBe(1), { timeout: SAVE_DRAFT_MS * 6 });
    before.unmount();
    restart();
    await repo.open(MOCK_TOOLS_ROOT);
    const after = await screen();
    await new Promise((r) => setTimeout(r, 20));
    expect(after.summary.value).toBe("");
  });

  it("stays in the field when it cannot be written down", async () => {
    const { summary } = await screen();
    failMock("keep_message", { kind: "store", message: "disk full" });
    await fireEvent.input(summary, { target: { value: "half" } });
    await waitFor(() => expect(saves()).toBe(1), { timeout: SAVE_DRAFT_MS * 6 });
    expect(summary.value).toBe("half");
  });
});
