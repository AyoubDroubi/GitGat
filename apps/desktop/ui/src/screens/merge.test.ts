import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, failMock, holdMock, mockCalls, mockGitCase, resetMock } from "../lib/mock";
import type { MockGitCase } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { drafts } from "../lib/stores/drafts.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Changes from "./Changes.svelte";

const INI = "Config/DefaultGame.ini";
const MAP = "Content/Maps/L_Forest.umap";
const text = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, " ").trim() ?? "";
const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);

async function openIn(which: MockGitCase) {
  resetMock();
  toasts.clear();
  drafts.clear();
  changes.filter = "";
  mockGitCase(which);
  await repo.open(MOCK_ROOT);
  await changes.refresh();
  const view = render(Changes);
  const pane = () => view.getByRole("region", { name: "Diff" });
  const show = async (path: string) => {
    changes.select({ path, side: "unstaged" });
    await waitFor(() => expect(text(pane())).toContain("feature/hero-level"));
  };
  return { view, pane, show, notice: () => view.queryByRole("status", { name: "Unfinished merge" }) };
}

describe("a merge that is not finished", () => {
  let screen: Awaited<ReturnType<typeof openIn>>;
  beforeEach(async () => (screen = await openIn("merge")));

  it("is said above the list, and nothing can be committed yet", () => {
    expect(text(screen.notice())).toContain("A merge is not finished. 2 files still have a conflict.");
    const go = screen.view.getByRole("button", { name: /Finish merge/ }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    expect(go.title).toBe("Solve the conflicts first");
  });

  it("keeps a message that was changed, over another screen and a restart", async () => {
    const field = (view: typeof screen.view) => view.getByLabelText("Summary") as HTMLInputElement;
    const proposed = field(screen.view).value;
    expect(proposed).toContain("Merge origin/main");
    await fireEvent.input(field(screen.view), { target: { value: "#12 Doors from main" } });
    screen.view.unmount();
    let view = render(Changes);
    expect(field(view).value).toBe("#12 Doors from main");
    drafts.flush();
    await waitFor(() => expect(sent("keep_merge_message")).toHaveLength(1));
    // As after a restart: only what was written down is left.
    view.unmount();
    drafts.clear();
    await changes.refresh();
    view = render(Changes);
    expect(field(view).value).toBe("#12 Doors from main");
    // The refresh after a save does not touch what is being typed.
    await fireEvent.input(field(view), { target: { value: "Doors" } });
    await changes.refresh();
    expect(field(view).value).toBe("Doors");
  });

  it("never sends the message to the repository that is opened meanwhile", async () => {
    const first = repo.summary!.generation;
    const type = (value: string) => fireEvent.input(screen.view.getByLabelText("Summary"), { target: { value } });
    const release = holdMock("open_repo");
    const opening = repo.open(MOCK_TOOLS_ROOT);
    await type("Doors from main");
    release();
    await opening;
    expect(repo.summary!.generation).not.toBe(first);
    drafts.flush();
    const calls = () => mockCalls.filter((c) => c.command === "keep_merge_message");
    await waitFor(() => expect(calls()).toHaveLength(1));
    expect(calls()[0]).toMatchObject({ repo: first, args: { message: "Doors from main" } });
  });

  it("shows whose the two versions are, and takes the one that is chosen", async () => {
    await screen.show(MAP);
    const pane = within(screen.pane());
    expect(text(screen.pane())).toContain("Choose the version that stays");
    expect(text(screen.pane())).toContain("Omar Saleh");
    expect(pane.queryByRole("button", { name: /Mark as resolved/ })).toBeNull();
    await fireEvent.click(pane.getByRole("button", { name: "Keep origin/main" }));
    await waitFor(() => expect(sent("take_version")).toHaveLength(1));
    expect(sent("take_version")[0]).toMatchObject({ path: MAP, side: "theirs" });
    await waitFor(() => expect(text(screen.notice())).toContain("1 file still has a conflict."));
  });

  it("offers a text file to be solved by hand as well", async () => {
    await screen.show(INI);
    const pane = within(screen.pane());
    expect(pane.getByRole("button", { name: "Mark as resolved…" })).toBeTruthy();
    expect(pane.getByRole("button", { name: "Keep feature/hero-level" })).toBeTruthy();
  });

  it("opens a conflict again that was marked as resolved", async () => {
    await screen.show(INI);
    await fireEvent.click(within(screen.pane()).getByRole("button", { name: "Mark as resolved…" }));
    const ask = document.querySelector("dialog[open]") as HTMLElement;
    await fireEvent.click(within(ask).getByRole("button", { name: "Mark as resolved" }));
    await waitFor(() => expect(text(screen.notice())).toContain("1 file still has a conflict."));
    await waitFor(() => expect(toasts.items.map((t) => t.message)).toContain("Marked 1 file as resolved."));
    toasts.items.find((t) => t.message === "Marked 1 file as resolved.")!.action!.run();
    await waitFor(() => expect(sent("unresolve")).toEqual([expect.objectContaining({ path: INI })]));
    await waitFor(() => expect(text(screen.notice())).toContain("2 files still have a conflict."));
  });

  it("asks to keep or delete a file that one side deleted", async () => {
    screen.view.unmount();
    screen = await openIn("merge-deleted");
    await screen.show(MAP);
    expect(text(screen.pane())).toContain("Keep this file or delete it?");
    await fireEvent.click(within(screen.pane()).getByRole("button", { name: "Delete the file" }));
    await waitFor(() => expect(sent("take_version")[0]).toMatchObject({ path: MAP, side: "theirs" }));
  });

  it("is finished with the message of git, also when all of mine stayed", async () => {
    drafts.of(MOCK_ROOT).summary = "my own next commit";
    drafts.of(MOCK_ROOT).typed();
    await changes.unstage(changes.staged.map((e) => e.path));
    for (const path of [MAP, INI]) await changes.takeVersion(path, "mine");
    await waitFor(() => expect(text(screen.notice())).toContain("No conflict is left."));
    const summary = screen.view.getByLabelText("Summary") as HTMLInputElement;
    expect(summary.value).toBe("Merge origin/main into feature/hero-level");
    const go = screen.view.getByRole("button", { name: /Finish merge/ }) as HTMLButtonElement;
    await waitFor(() => expect(go.disabled).toBe(false));
    await fireEvent.click(go);
    await waitFor(() => expect(screen.notice()).toBeNull());
    expect(sent("commit")[0].message).toBe("Merge origin/main into feature/hero-level");
    // What the person had typed before waits for its own commit.
    await waitFor(() =>
      expect((screen.view.getByLabelText("Summary") as HTMLInputElement).value).toBe("my own next commit"),
    );
  });

  it("lets a choice be changed, also for a file that is not in the list any more", async () => {
    await changes.takeVersion(MAP, "mine");
    const again = await waitFor(() => within(screen.notice()!).getByRole("button", { name: "Choose again" }));
    await fireEvent.click(again);
    await waitFor(() => expect(text(screen.pane())).toContain("Choose the version that stays"));
    await fireEvent.click(await within(screen.pane()).findByRole("button", { name: "Keep origin/main" }));
    await waitFor(() => expect(sent("take_version")).toHaveLength(2));
  });

  it("is aborted only after a question", async () => {
    await fireEvent.click(within(screen.notice()!).getByRole("button", { name: "Abort merge…" }));
    const dialog = within(screen.view.container.querySelector<HTMLElement>("dialog.abort[open]")!);
    expect(dialog.getByText(/Choices you made for conflicts are lost/)).toBeTruthy();
    expect(sent("abort_merge")).toEqual([]);
    await fireEvent.click(dialog.getByRole("button", { name: "Abort merge" }));
    await waitFor(() => expect(screen.notice()).toBeNull());
    expect(toasts.items.map((t) => t.message).join()).toMatch(/Merge aborted\. Gate keeps what \d+ files? held for 14 days\./);
  });

  it("stays when aborting would throw a file away, and says which", async () => {
    failMock("abort_merge", { kind: "would_overwrite", message: "`own.txt` is staged and not part of the merge" });
    await changes.abortMerge();
    expect(screen.notice()).toBeTruthy();
    expect(toasts.items.map((t) => t.message).join()).toContain("own.txt");
  });
});

describe("a rebase from another program", () => {
  it("is named, without a choice of a side", async () => {
    const { view } = await openIn("rebase");
    const notice = view.getByRole("status", { name: "Unfinished rebase" });
    expect(text(notice)).toContain("A rebase was started in another program. Finish or abort it there.");
    expect(within(notice).queryByRole("button")).toBeNull();
    changes.select({ path: INI, side: "unstaged" });
    await waitFor(() => expect(text(view.getByRole("region", { name: "Diff" }))).toContain("This file has a conflict"));
    expect(view.queryByRole("button", { name: /^Keep/ })).toBeNull();
    expect(sent("merge_versions")).toEqual([]);
  });
});
