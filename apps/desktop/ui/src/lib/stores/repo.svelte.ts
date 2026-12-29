import * as api from "../api";
import { route } from "../route.svelte";
import type { BranchView, RecentEntry, RemovedRecent, RepoSummary, Startable } from "../types";
import { friendly, friendlyMessage } from "../messages";
import { drafts } from "./drafts.svelte";
import { toasts } from "./toast.svelte";

type OpenListener = (summary: RepoSummary | null) => void;

/** The open repository, its head branch and the recents list. */
class RepoStore {
  summary = $state<RepoSummary | null>(null);
  recents = $state<RecentEntry[]>([]);
  head = $state<BranchView | null>(null);
  opening = $state(false);
  /** The app has just started and looks for the repository to open again. */
  starting = $state(false);
  /**
   * Grows with every open and close, also of the same folder. A screen that
   * loads its own data does so in an effect on this: it may be shown before
   * the repository is open, and each open empties the stores.
   */
  opened = $state(0);

  private listeners: OpenListener[] = [];
  private openSeq = 0;
  /** Grows with every close: an open that was asked for before it is dropped. */
  private closed = 0;

  /** Called after every successful open (and on close with `null`). */
  onOpen(listener: OpenListener): () => void {
    this.listeners.push(listener);
    return () => {
      this.listeners = this.listeners.filter((l) => l !== listener);
    };
  }

  async loadRecents(): Promise<void> {
    try {
      this.recents = await api.recentRepos();
    } catch (e) {
      toasts.error(e);
    }
  }

  /** The folder that the question "Start a repository here?" is about. */
  startable = $state.raw<{ path: string; found: Startable } | null>(null);

  /** Opens `path`; true on success. Errors are shown as a toast unless `silent`. */
  async open(path: string, { silent = false }: { silent?: boolean } = {}): Promise<boolean> {
    const seq = ++this.openSeq;
    const { closed } = this;
    this.opening = true;
    // The message of a merge is kept with the repository that is still open here.
    drafts.flush();
    try {
      const summary = await api.openRepo(path);
      // Answers of two opens can come in any order; what the backend has open
      // is always the one with the highest generation.
      if (closed !== this.closed || summary.generation <= (this.summary?.generation ?? 0)) return false;
      this.summary = summary;
      api.useRepo(summary);
      this.opened++;
      this.head = null;
      for (const w of summary.warnings) toasts.info(w.message);
      for (const l of this.listeners) l(summary);
      void this.loadRecents();
      void this.refreshHead();
      return true;
    } catch (e) {
      // Refused: an open that started later was faster, and its answer comes too.
      if (seq !== this.openSeq || silent || api.isRefused(e)) return false;
      const error = api.toApiError(e);
      const found = error.kind === "not_a_repository" ? await api.startable(path).catch(() => null) : null;
      if (seq !== this.openSeq) return false;
      if (found) this.startable = { path, found };
      else toasts.error(friendly(error));
      return false;
    } finally {
      if (seq === this.openSeq) this.opening = false;
    }
  }

  /**
   * On launch: reopens the most recent repository whose folder still exists.
   * Silent: a failure (moved, no longer a repository) just leaves the
   * no-repository screen with its recents list. False when nothing opened.
   */
  async reopenLast(): Promise<boolean> {
    let list: RecentEntry[];
    this.starting = true;
    try {
      list = await api.recentRepos();
    } catch {
      return false;
    } finally {
      this.starting = false;
    }
    this.recents = list;
    if (this.summary || this.opening) return false;
    const last = list.find((r) => r.exists);
    return last ? this.open(last.path, { silent: true }) : false;
  }

  /** Forgets a recent entry (any entry, a missing folder included), and offers Undo. */
  async removeRecent(path: string): Promise<void> {
    const name = this.recents.find((r) => r.path === path)?.name ?? path;
    try {
      const removed = await api.removeRecent(path);
      if (removed.length > 0) {
        toasts.undo(`${name} was removed from the list. The folder was not touched.`, () => void this.putBack(removed));
      }
    } catch (e) {
      toasts.error(e);
    }
    await this.loadRecents();
  }

  private async putBack(removed: RemovedRecent[]): Promise<void> {
    try {
      await api.putBackRecent(removed);
    } catch (e) {
      toasts.error(e);
    }
    await this.loadRecents();
  }

  /** The folder of a recent entry moved: the person shows where it is now, and it takes the place of the old one. */
  async locate(old: string): Promise<boolean> {
    if (!(await this.pickAndOpen())) return false;
    try {
      const root = this.summary?.root;
      if (root && root.toLowerCase() !== old.toLowerCase()) await this.moveRecent(old, root);
    } catch (e) {
      toasts.error(e);
    }
    await this.loadRecents();
    return true;
  }

  /** Takes the old entry off the list. A commit message typed there goes along. */
  private async moveRecent(old: string, root: string): Promise<void> {
    // Both are read before anything goes: a failure here leaves the old entry as it is.
    const [typed, kept] = [await api.typedMessage(old), await api.typedMessage(root)];
    const draft = drafts.of(root);
    const has = (m: { summary: string; description: string }) => m.summary !== "" || m.description !== "";
    // The new place has a message of its own: neither of the two is thrown away.
    if (has(typed) && (has(draft) || has(kept))) return;
    await api.removeRecent(old);
    if (!has(typed)) return;
    draft.summary = typed.summary;
    draft.description = typed.description;
    draft.typed();
  }

  /**
   * For an operation that starts now. `isOpen`: its repository is still the
   * open one. `say`: what to tell the person about it, with the name of its
   * repository once another one is open. `failed`: tells about its error.
   */
  here(): { isOpen: () => boolean; say: (text: string) => string; failed: (e: unknown) => void } {
    const { opened } = this;
    const name = this.summary?.name;
    const isOpen = () => opened === this.opened;
    const say = (text: string) => (isOpen() ? text : `${name}: ${text}`);
    const failed = (e: unknown) => {
      const err = api.toApiError(e);
      if (isOpen() || api.isRefused(err)) toasts.error(friendly(err));
      else toasts.error({ message: say(friendlyMessage(err)) });
    };
    return { isOpen, say, failed };
  }

  /** Folder dialog, then open. */
  async pickAndOpen(): Promise<boolean> {
    let path: string | null;
    try {
      path = await api.pickFolder();
    } catch (e) {
      toasts.error(e);
      return false;
    }
    if (!path) return false;
    const ok = await this.open(path);
    if (ok) route.go("changes");
    return ok;
  }

  /** Forgets the open repository (UI side only; tests and future close). */
  close(): void {
    this.openSeq++;
    this.closed++;
    this.opened++;
    this.summary = null;
    api.useRepo(null);
    this.head = null;
    this.opening = false;
    for (const l of this.listeners) l(null);
  }

  /** Reloads the head branch (ahead/behind) after commits and syncs. */
  async refreshHead(): Promise<void> {
    if (!this.summary) return;
    const { opened } = this;
    try {
      const [branches, at] = await Promise.all([api.listBranches(), api.head()]);
      if (opened !== this.opened || !this.summary) return;
      this.head = branches.find((b) => b.isHead) ?? null;
      // A switch (here or outside the app) moves the branch shown everywhere.
      const { branch, detachedAt } = at;
      if (this.summary.branch !== branch || this.summary.detachedAt !== detachedAt) {
        this.summary = { ...this.summary, branch, detachedAt };
      }
    } catch (e) {
      if (opened !== this.opened || api.isRefused(e)) return;
      // Ahead/behind is decoration; the status call reports real problems.
      this.head = null;
    }
  }
}

export const repo = new RepoStore();
