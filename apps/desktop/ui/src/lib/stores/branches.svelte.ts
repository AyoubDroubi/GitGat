import * as api from "../api";
import { isOver, isRefused, toApiError } from "../api";
import { friendlyMessage } from "../messages";
import type { BranchView, RemoteBranchView } from "../types";
import { changes } from "./changes.svelte";
import { history } from "./history.svelte";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

/** A switch refused to keep something from being lost. */
export interface SwitchBlock {
  /**
   * `changes`: tracked files have changes (`dirty_worktree`). `commits`: the
   * commits made without a branch belong to nothing else (`unreferenced_commits`).
   */
  reason: "changes" | "commits";
  target: string;
  /** Branch the user is on. */
  from: string | null;
  /** Changed tracked files, when the status is known. */
  count: number | null;
}

/** Local name a remote branch is checked out as: `origin/feature/x` → `feature/x`. */
export function localNameOf(remote: string): string {
  const cut = remote.indexOf("/");
  return cut < 0 ? remote : remote.slice(cut + 1);
}

/** Local and remote branches and the branch operations (not network sync). */
class BranchesStore {
  local = $state<BranchView[]>([]);
  remote = $state<RemoteBranchView[]>([]);
  loaded = $state(false);
  /** The first load failed: shown in place with Try again. */
  error = $state<string | null>(null);
  /** A switch/create/delete is running. */
  busy = $state(false);
  blocked = $state<SwitchBlock | null>(null);
  /** Branch a running switch goes to (shown as progress in the top bar). */
  switching = $state<string | null>(null);

  /** The last ones checked out, without the present one. */
  recent = $state<string[]>([]);
  /** Asked for from elsewhere: the Branches screen opens its dialog with this name. */
  wanted = $state<string | null>(null);
  /** Where that branch starts, if not at the present one: a commit, and what to call it. */
  wantedStart = $state.raw<{ id: string; label: string } | null>(null);

  private seq = 0;

  /** Remote branches without a local branch tracking them. */
  untracked = $derived(
    this.remote.filter((r) => !this.local.some((l) => l.upstream === r.name || l.name === localNameOf(r.name))),
  );

  constructor() {
    repo.onOpen(() => this.reset());
  }

  reset(): void {
    this.seq++;
    this.local = [];
    this.remote = [];
    this.loaded = false;
    this.error = null;
    this.busy = false;
    this.blocked = null;
    this.switching = null;
    this.recent = [];
    this.wanted = null;
    this.wantedStart = null;
  }

  /** Without it the list shows all branches in one part. */
  async loadRecent(): Promise<void> {
    const here = repo.here();
    try {
      const names = await api.recentBranches();
      if (here.isOpen()) this.recent = names.filter((n) => this.local.some((b) => b.name === n && !b.isHead)).slice(0, 5);
    } catch {
      // As said above.
    }
  }

  async refresh(): Promise<void> {
    if (!repo.summary) return;
    const seq = ++this.seq;
    try {
      const [local, remote] = await Promise.all([api.listBranches(), api.listRemoteBranches()]);
      if (seq !== this.seq) return;
      this.local = local;
      this.remote = remote;
      this.loaded = true;
      this.error = null;
    } catch (e) {
      if (seq !== this.seq || isOver(e)) return;
      if (!this.loaded) this.error = toApiError(e).message;
      // A list reload (after a sync, a switch or outside changes), not a user action.
      else toasts.error(e, { background: true });
    }
  }

  /** Switches; a dirty tree shows the blocked-switch alert. True on success. */
  async switchTo(name: string): Promise<boolean> {
    if (this.busy) return false;
    const here = repo.here();
    this.busy = true;
    this.blocked = null;
    this.switching = name;
    try {
      await api.switchBranch(name);
      toasts.success(here.say(`Switched to ${name}`));
      return true;
    } catch (e) {
      const err = toApiError(e);
      if (here.isOpen() && err.kind === "dirty_worktree") {
        const entries = changes.view?.entries;
        this.blocked = {
          reason: "changes",
          target: name,
          from: repo.head?.name ?? repo.summary?.branch ?? null,
          count: entries ? entries.filter((x) => x.conflicted || x.staged !== null || (x.unstaged !== null && x.unstaged !== "?")).length : null,
        };
      } else if (here.isOpen() && err.kind === "unreferenced_commits") {
        this.blocked = { reason: "commits", target: name, from: null, count: null };
      } else here.failed(err);
      return false;
    } finally {
      if (here.isOpen()) {
        this.busy = false;
        this.switching = null;
      }
      // Also after an error: with files in use the branch did change.
      await this.afterChange();
    }
  }

  /**
   * Creates `name` at `start`. Resolves with the error message to show
   * inline (invalid name and the like), "" if it was told, or null on success.
   */
  async create(name: string, start: string | undefined): Promise<string | null> {
    if (this.busy) return null;
    const here = repo.here();
    this.busy = true;
    try {
      await api.createBranch(name, start);
      toasts.success(here.say(`Created ${name}`));
      if (here.isOpen() && this.blocked?.reason === "commits") this.blocked = null;
      return null;
    } catch (e) {
      if (isRefused(e)) {
        here.failed(e);
        return "";
      }
      return here.say(friendlyMessage(toApiError(e)));
    } finally {
      if (here.isOpen()) this.busy = false;
      await this.refresh();
      void history.refresh();
    }
  }

  /** Resolves with why it did not work, for the dialog; null when it did. */
  async rename(old: string, name: string): Promise<string | null> {
    if (this.busy) return null;
    const here = repo.here();
    this.busy = true;
    try {
      await api.renameBranch(old, name);
      toasts.success(here.say(`Renamed ${old} to ${name}`));
      return null;
    } catch (e) {
      return here.say(friendlyMessage(toApiError(e)));
    } finally {
      if (here.isOpen()) this.busy = false;
      await Promise.all([this.refresh(), repo.refreshHead()]);
      void history.refresh();
    }
  }

  async removeMerged(names: string[]): Promise<void> {
    if (this.busy || names.length === 0) return;
    const here = repo.here();
    this.busy = true;
    try {
      await api.deleteMerged(names);
      toasts.success(here.say(names.length === 1 ? `Deleted ${names[0]}` : `Deleted ${names.length} branches`));
    } catch (e) {
      here.failed(e);
    } finally {
      if (here.isOpen()) this.busy = false;
      await this.refresh();
      void history.refresh();
    }
  }

  async remove(name: string): Promise<boolean> {
    if (this.busy) return false;
    const here = repo.here();
    this.busy = true;
    try {
      await api.deleteBranch(name);
      toasts.success(here.say(`Deleted ${name}`));
      return true;
    } catch (e) {
      here.failed(e);
      return false;
    } finally {
      if (here.isOpen()) this.busy = false;
      await this.refresh();
      void history.refresh();
    }
  }

  /** Remote "Check out": a tracking local branch, then a switch to it. */
  async checkout(remote: string): Promise<boolean> {
    const name = localNameOf(remote);
    const here = repo.here();
    if (!this.local.some((b) => b.name === name)) {
      const problem = await this.create(name, remote);
      if (problem !== null) {
        if (problem) toasts.error({ message: problem });
        return false;
      }
      if (!here.isOpen()) return false;
    }
    return this.switchTo(name);
  }

  private async afterChange(): Promise<void> {
    await Promise.all([this.refresh(), repo.refreshHead(), changes.refresh(), history.refresh()]);
  }
}

export const branches = new BranchesStore();
