// Screens shown before a repository is open, and answers that arrive after another one is.
import { render, waitFor } from "@testing-library/svelte";
import { tick } from "svelte";
import { beforeEach, describe, expect, it } from "vitest";
import * as api from "../lib/api";
import { MOCK_ROOT, MOCK_TOOLS_ROOT as TOOLS_ROOT, answerMock, holdMock, mockCalls, resetMock } from "../lib/mock";
import { assets } from "../lib/stores/assets.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { sync } from "../lib/stores/sync.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Assets from "./Assets.svelte";
import Branches from "./Branches.svelte";
import Changes from "./Changes.svelte";
import History from "./History.svelte";

const settle = () => new Promise((r) => setTimeout(r, 20));
const messages = () => toasts.items.map((t) => t.message);

beforeEach(() => {
  repo.close();
  resetMock();
  toasts.clear();
});

const SCREENS = [
  ["History", History, () => history.loaded],
  ["Branches", Branches, () => branches.loaded],
  ["Assets", Assets, () => assets.head !== null || assets.error !== null],
  ["Changes", Changes, () => changes.view !== null],
] as const;

describe.each(SCREENS)("%s", (_name, Screen, loaded) => {
  it("loads when it was opened before the repository", async () => {
    const release = holdMock("open_repo");
    const opened = repo.open(MOCK_ROOT);
    const { container } = render(Screen);
    await settle();
    release();
    await opened;
    await waitFor(() => expect(loaded()).toBe(true));
    await tick();
    expect(container.textContent).not.toMatch(/Loading (history|branches)/);
  });

  it("loads again when a repository opens while it is shown, also the same one", async () => {
    await repo.open(MOCK_ROOT);
    render(Screen);
    await waitFor(() => expect(loaded()).toBe(true));
    for (const root of [TOOLS_ROOT, TOOLS_ROOT]) {
      await repo.open(root);
      await waitFor(() => expect(loaded()).toBe(true));
    }
  });
});

describe("an answer for the repository before", () => {
  beforeEach(() => repo.open(MOCK_ROOT));

  it("never shows in History", async () => {
    await settle();
    const old = await api.historyPage(0, 100);
    const give = answerMock("history_page");
    render(History);
    await settle();
    await repo.open(TOOLS_ROOT);
    await waitFor(() => expect(history.loaded).toBe(true));
    const own = history.rows.map((r) => r.id);
    give(old);
    await settle();
    expect(history.rows.map((r) => r.id)).toEqual(own);
    expect(own).not.toEqual(old.rows.map((r) => r.id));
  });

  it("never shows in Branches", async () => {
    await settle();
    const old = await api.listRemoteBranches();
    expect(old.length).toBeGreaterThan(0);
    const give = answerMock("list_remote_branches");
    render(Branches);
    await settle();
    await repo.open(TOOLS_ROOT);
    await waitFor(() => expect(branches.loaded).toBe(true));
    const own = branches.remote.map((b) => b.name);
    give(old);
    await settle();
    expect(branches.remote.map((b) => b.name)).toEqual(own);
  });

  it("never shows in Assets", async () => {
    await settle();
    const old = await api.loadAssets();
    const give = answerMock("load_assets");
    render(Assets);
    await settle();
    await repo.open(TOOLS_ROOT);
    // The fixture's second repository has no default branch, so no list.
    await waitFor(() => expect(assets.error?.kind).toBe("no_default_branch"));
    give(old);
    await settle();
    expect(assets.summary).toBeNull();
    expect(assets.error?.kind).toBe("no_default_branch");
  });

  it("never shows in Changes", async () => {
    await settle();
    const old = await api.getStatus();
    const give = answerMock("get_status");
    void changes.refresh();
    await repo.open(TOOLS_ROOT);
    await waitFor(() => expect(changes.view?.root).toBe(TOOLS_ROOT));
    give({ ...old, generation: 9999 });
    await settle();
    expect(changes.view?.root).toBe(TOOLS_ROOT);
  });

  it("does not take away the head branch when it is a failure", async () => {
    await settle();
    const give = answerMock("head");
    const late = repo.refreshHead();
    await repo.open(TOOLS_ROOT);
    await waitFor(() => expect(repo.head).not.toBeNull());
    give(Promise.reject({ kind: "process", message: "gone" }));
    await late;
    expect(repo.head).not.toBeNull();
  });
});

describe("an operation that ends after another repository opened", () => {
  beforeEach(async () => {
    await repo.open(MOCK_ROOT);
    await changes.refresh();
    toasts.clear();
  });
  const fails = (kind: string, more = {}) => Promise.reject({ kind, message: "`main` is so", ...more });

  it("a refused switch does not show its alert there", async () => {
    const give = answerMock("switch_branch");
    const done = branches.switchTo("main");
    await repo.open(TOOLS_ROOT);
    give(fails("dirty_worktree"));
    await done;
    expect(branches.blocked).toBeNull();
  });

  it("does not end an operation of the new repository", async () => {
    const first = answerMock("switch_branch");
    const done = branches.switchTo("main");
    await repo.open(TOOLS_ROOT);
    const second = answerMock("switch_branch");
    const other = branches.switchTo("main");
    first(null);
    await done;
    expect(branches.busy).toBe(true);
    second(null);
    await other;
    expect(branches.busy).toBe(false);
  });

  it("names its repository when files were left there", async () => {
    const give = answerMock("switch_branch");
    const done = branches.switchTo("main");
    await repo.open(TOOLS_ROOT);
    give(fails("files_in_use", { files: [{ path: "a", state: "previous", isNew: false }] }));
    await done;
    expect(messages()[0]).toMatch(/^ShafaqGame: /);
  });

  it("a remote branch is not checked out in the new repository", async () => {
    const give = answerMock("create_branch");
    const done = branches.checkout("origin/feature/archer-ai");
    await repo.open(TOOLS_ROOT);
    mockCalls.length = 0;
    give(null);
    expect(await done).toBe(false);
    expect(mockCalls.some((c) => c.command === "switch_branch")).toBe(false);
  });

  it("a waiting discard is not run on the files of the new repository", async () => {
    const give = answerMock("stage_paths");
    const first = changes.stage(["a"]);
    const second = changes.discard(["Config/DefaultGame.ini"]);
    await repo.open(TOOLS_ROOT);
    mockCalls.length = 0;
    give(null);
    await Promise.all([first, second]);
    expect(mockCalls.some((c) => c.command === "discard_paths")).toBe(false);
  });

  it("a fetch does not count as one of the new repository", async () => {
    await sync.run("fetch");
    expect(sync.lastFetched).not.toBeNull();
    const give = answerMock("fetch");
    const done = sync.run("fetch");
    await repo.open(TOOLS_ROOT);
    expect(sync.lastFetched).toBeNull();
    give(null);
    await done;
    expect(sync.lastFetched).toBeNull();
  });

  it("a commit is reported with its own branch", async () => {
    const branch = repo.summary!.branch!;
    const give = answerMock("commit");
    const done = changes.commit("x");
    await repo.open(TOOLS_ROOT);
    give("0123456789abcdef");
    await done;
    expect(messages()).toContain(`ShafaqGame: Committed 0123456 to ${branch}`);
  });
});
