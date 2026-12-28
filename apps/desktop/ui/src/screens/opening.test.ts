// Screens shown before a repository is open, and answers that arrive after another one is.
import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { beforeEach, describe, expect, it } from "vitest";
import * as api from "../lib/api";
import {
  MOCK_ROOT,
  MOCK_TOOLS_ROOT as TOOLS_ROOT,
  answerMock,
  failMock,
  holdMock,
  mockCalls,
  mockEmitRepoChanged,
  mockInvoke,
  resetMock,
} from "../lib/mock";
import { assets } from "../lib/stores/assets.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { REPO_CHANGED_DEBOUNCE_MS, changes } from "../lib/stores/changes.svelte";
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
    expect(container.textContent).not.toMatch(/(Loading|Reading) (the )?(history|branches)/);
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

describe("the identity of the repository", () => {
  const tones = () => toasts.items.map((t) => t.tone);
  const sent = (command: string) => mockCalls.filter((c) => c.command === command);

  beforeEach(async () => {
    await repo.open(MOCK_ROOT);
    await changes.refresh();
    toasts.clear();
    mockCalls.length = 0;
  });

  it("goes with every command, and each open has its own", async () => {
    const first = repo.summary!.generation;
    await changes.stage(["Config/DefaultEngine.ini"]);
    await settle();
    expect(new Set(mockCalls.map((c) => c.repo))).toEqual(new Set([first]));
    await repo.open(MOCK_ROOT);
    expect(repo.summary!.generation).toBeGreaterThan(first);
    mockCalls.length = 0;
    await changes.refresh();
    expect(sent("get_status").every((c) => c.repo === repo.summary!.generation)).toBe(true);
  });

  /** The backend has opened another repository; its answer is still on the way. */
  async function backendAhead() {
    await mockInvoke("open_repo", { path: TOOLS_ROOT });
    mockCalls.length = 0;
  }

  it.each([
    ["discard_paths", () => changes.discard(["Config/DefaultEngine.ini"])],
    ["stage_paths", () => changes.stage(["Config/DefaultEngine.ini"])],
    ["commit", () => changes.commit("x")],
    ["switch_branch", () => branches.switchTo("main")],
    ["delete_branch", () => branches.remove("main")],
    ["create_branch", () => branches.create("x", "main")],
    ["create_branch", () => branches.checkout("origin/feature/archer-ai")],
    ["push", () => sync.run("push")],
  ])("%s is refused calmly in between, and not sent again", async (command, act) => {
    await backendAhead();
    await act();
    await settle();
    expect(sent(command)).toHaveLength(1);
    expect(tones()).toEqual(["info"]);
    expect(messages()[0]).toMatch(/another repository/i);
    expect(branches.blocked).toBeNull();
    await repo.open(TOOLS_ROOT);
    await settle();
    expect(sent(command)).toHaveLength(1);
  });

  it("a refused read says nothing", async () => {
    await backendAhead();
    await Promise.all([
      changes.refresh(),
      branches.refresh(),
      history.load(),
      assets.load(),
      repo.refreshHead(),
      changes.loadDiff(true),
    ]);
    expect(toasts.items).toHaveLength(0);
    expect([changes.error, branches.error, history.error, assets.error]).toEqual([null, null, null, null]);
  });

  it("an open that was overtaken says nothing and changes nothing", async () => {
    const release = holdMock("open_repo");
    const slow = repo.open(MOCK_ROOT);
    await settle();
    const late = holdMock("open_repo");
    late();
    expect(await repo.open(TOOLS_ROOT)).toBe(true);
    release();
    expect(await slow).toBe(false);
    expect(repo.summary?.root).toBe(TOOLS_ROOT);
    expect(toasts.items).toHaveLength(0);
    await changes.refresh();
    expect(changes.view?.root).toBe(TOOLS_ROOT);
  });

  it("shows the repository the backend has when the open after it fails", async () => {
    const release = holdMock("open_repo");
    const first = repo.open(TOOLS_ROOT);
    await settle();
    holdMock("open_repo")();
    failMock("open_repo", { kind: "not_a_repository", message: "no" });
    expect(await repo.open("D:\\nope")).toBe(false);
    release();
    await first;
    expect(repo.summary?.root).toBe(TOOLS_ROOT);
    await changes.refresh();
    expect(changes.view?.root).toBe(TOOLS_ROOT);
  });

  it("a failed open leaves the one before usable", async () => {
    failMock("open_repo", { kind: "not_a_repository", message: "no" });
    expect(await repo.open("D:\\nope")).toBe(false);
    toasts.clear();
    await changes.stage(["Config/DefaultEngine.ini"]);
    expect(toasts.items).toHaveLength(0);
    expect(changes.staged.some((e) => e.path === "Config/DefaultEngine.ini")).toBe(true);
  });

  it("file events of another repository do nothing", async () => {
    await changes.startWatching();
    const old = repo.summary!.generation;
    const wait = () => new Promise((r) => setTimeout(r, REPO_CHANGED_DEBOUNCE_MS + 50));
    // One that came just before the other repository opened, and one after.
    mockEmitRepoChanged(old);
    await repo.open(TOOLS_ROOT);
    await settle();
    mockCalls.length = 0;
    mockEmitRepoChanged(old);
    await wait();
    expect(sent("get_status")).toHaveLength(0);
    mockEmitRepoChanged();
    await wait();
    expect(sent("get_status")).toHaveLength(1);
    changes.stopWatching();
  });

  it("a running sync, commit or stage does not hold up the next repository", async () => {
    const gives = ["push", "commit", "stage_paths"].map(answerMock);
    const running = [sync.run("push"), changes.commit("x"), changes.stage(["a"])];
    expect([sync.running, changes.committing, changes.busy]).toEqual(["push", true, true]);
    await repo.open(TOOLS_ROOT);
    expect([sync.running, changes.committing, changes.busy]).toEqual([null, false, false]);
    const own = answerMock("fetch");
    const fetching = sync.run("fetch");
    expect(sync.running).toBe("fetch");
    for (const give of gives) give("0123456789abcdef");
    await Promise.all(running);
    expect(sync.running).toBe("fetch");
    expect(messages().filter((m) => m.startsWith("ShafaqGame: "))).toHaveLength(2);
    own(null);
    await fetching;
    expect(sync.running).toBeNull();
  });

  it("a question about files of the repository before goes away with it", async () => {
    const { container, findByRole } = render(Changes);
    await fireEvent.click(await findByRole("button", { name: "Discard…" }));
    const dialog = await waitFor(() => {
      const d = container.querySelector<HTMLElement>("dialog[open]");
      expect(d).not.toBeNull();
      return d!;
    });
    await repo.open(TOOLS_ROOT);
    await tick();
    expect(dialog.hasAttribute("open")).toBe(false);
    for (const b of within(dialog).queryAllByRole("button", { hidden: true })) await fireEvent.click(b);
    await settle();
    expect(sent("discard_paths")).toHaveLength(0);
  });

  it("a question about a branch of the repository before goes away with it", async () => {
    const { container, findAllByRole } = render(Branches);
    await fireEvent.click((await findAllByRole("button", { name: "Delete…" }))[0]);
    const dialog = await waitFor(() => {
      const d = container.querySelector<HTMLElement>("dialog[open]");
      expect(d).not.toBeNull();
      return d!;
    });
    await repo.open(TOOLS_ROOT);
    await tick();
    expect(dialog.hasAttribute("open")).toBe(false);
    for (const b of within(dialog).queryAllByRole("button", { hidden: true })) await fireEvent.click(b);
    await settle();
    expect(sent("delete_branch")).toHaveLength(0);
  });
});
