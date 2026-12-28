import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { closeMenu } from "../lib/menu";
import { MOCK_ROOT, failMock, mockCalls, mockGitCase, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { drafts } from "../lib/stores/drafts.svelte";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Changes from "./Changes.svelte";
import History from "./History.svelte";

const text = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, " ").trim() ?? "";
const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);
const said = () => toasts.items.map((t) => t.message).join(" | ");

beforeEach(async () => {
  resetMock();
  mockGitCase(null);
  toasts.clear();
  drafts.clear();
  history.reset();
  changes.filter = "";
  await repo.open(MOCK_ROOT);
  await repo.refreshHead();
  await changes.refresh();
});
afterEach(() => closeMenu(false));

describe("the last commit", () => {
  const line = (c: HTMLElement) => c.querySelector<HTMLElement>(".last-commit");

  it("can be taken back from the message, and its text returns", async () => {
    const { getByLabelText } = render(Changes);
    const files = changes.stagedTotal;
    await changes.commit("feat: hero door\n\nWith a lock.");
    expect(said()).toContain(`Committed ${files} ${files === 1 ? "file" : "files"} to feature/hero-level.`);
    toasts.items.find((t) => t.action)!.action!.run();
    await waitFor(() => expect(sent("undo_commit")).toHaveLength(1));
    await waitFor(() => expect((getByLabelText("Summary") as HTMLInputElement).value).toBe("feat: hero door"));
    expect((getByLabelText("Description") as HTMLTextAreaElement).value).toBe("With a lock.");
    await waitFor(() => expect(changes.stagedTotal).toBe(files));
  });

  it("stays offered below the message field, until it is taken back", async () => {
    const { container } = render(Changes);
    expect(line(container)).toBeNull();
    await changes.commit("feat: hero door");
    await waitFor(() => expect(text(line(container))).toBe("Last commit: feat: hero door · Undo"));
    await fireEvent.click(within(line(container)!).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(line(container)).toBeNull());
    expect(toasts.items.some((t) => t.action)).toBe(false);
  });

  it("is not offered once it can't be taken back", async () => {
    const { container } = render(Changes);
    await changes.commit("feat: hero door");
    await waitFor(() => expect(line(container)).toBeTruthy());
    // A push, or a commit from another program.
    repoIsPushed();
    await changes.refresh();
    await waitFor(() => expect(line(container)).toBeNull());
  });

  it("never replaces a message that is being written", async () => {
    render(Changes);
    await changes.commit("feat: hero door");
    drafts.of(MOCK_ROOT).summary = "the next one";
    await changes.undoCommit();
    expect(drafts.of(MOCK_ROOT).summary).toBe("the next one");
  });

  function repoIsPushed() {
    failMock("can_undo_commit", { kind: "invalid_input", message: "this commit is on the server" });
  }
});

describe("Revert in the history", () => {
  async function ask(name: RegExp) {
    const view = render(History);
    await fireEvent.contextMenu(await view.findByRole("button", { name }));
    const item = [...document.querySelectorAll(".ctx-item")].find((e) => text(e).startsWith("Revert this commit…"))!;
    await fireEvent.click(item);
    return view;
  }
  const dialog = (c: HTMLElement) => c.querySelector<HTMLElement>("dialog.revert[open]");
  const FIRST = () => new RegExp(history.rows.find((r) => r.parents.length === 1)!.summary.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));

  it("says what will happen, and makes a new commit only then", async () => {
    await history.load();
    const { container } = await ask(FIRST());
    await waitFor(() => expect(dialog(container)).toBeTruthy());
    expect(text(dialog(container))).toContain("Make a new commit that undoes this one?");
    expect(text(dialog(container))).toContain("The old commit stays in the history. Nothing is pushed.");
    expect(sent("revert")).toEqual([]);
    await fireEvent.click(within(dialog(container)!).getByRole("button", { name: "Make the commit" }));
    await waitFor(() => expect(sent("revert")).toHaveLength(1));
    expect(sent("revert")[0].head).toBe(history.rows.find((r) => r.id === sent("revert")[0].head)?.id);
    await waitFor(() => expect(dialog(container)).toBeNull());
  });

  it("stops when a file was changed again after it", async () => {
    mockGitCase("revert-stops");
    await history.load();
    const { container } = await ask(FIRST());
    await waitFor(() => expect(text(dialog(container))).toContain("This commit can’t be undone cleanly"));
    expect(text(dialog(container))).toContain("Gate did not change anything.");
    expect(text(dialog(container))).toContain("Omar Saleh");
    expect(within(dialog(container)!).queryByRole("button", { name: "Make the commit" })).toBeNull();
  });

  it("gives the reason when it can't be looked at", async () => {
    await history.load();
    failMock("revert_preview", { kind: "invalid_input", message: "a merge can't be reverted here" });
    const { container } = await ask(FIRST());
    await waitFor(() => expect(said()).toContain("a merge can't be reverted here"));
    expect(dialog(container)).toBeNull();
  });
});
