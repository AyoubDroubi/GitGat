import * as api from "../api";
import { route } from "../route.svelte";
import type { BranchView, RecentEntry, RepoSummary } from "../types";
import { friendly } from "../messages";
import { toasts } from "./toast.svelte";

type OpenListener = (summary: RepoSummary | null) => void;

/** The open repository, its head branch and the recents list. */
class RepoStore {
  summary = $state<RepoSummary | null>(null);
  recents = $state<RecentEntry[]>([]);
  head = $state<BranchView | null>(null);
  opening = $state(false);
  /**
   * Grows with every open and close, also of the same folder. A screen that
   * loads its own data does so in an effect on this: it may be shown before
   * the repository is open, and each open empties the stores.
   */
  opened = $state(0);

  private listeners: OpenListener[] = [];
  private openSeq = 0;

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

  /** Opens `path`; true on success. Errors are shown as a toast unless `silent`. */
  async open(path: string, { silent = false }: { silent?: boolean } = {}): Promise<boolean> {
    const seq = ++this.openSeq;
    this.opening = true;
    try {
      const summary = await api.openRepo(path);
      // A newer open started meanwhile: the backend already switched to it.
      if (seq !== this.openSeq) return false;
      this.summary = summary;
      this.opened++;
      this.head = null;
      for (const w of summary.warnings) toasts.info(w.message);
      for (const l of this.listeners) l(summary);
      void this.loadRecents();
      void this.refreshHead();
      return true;
    } catch (e) {
      if (seq === this.openSeq && !silent) toasts.error(friendly(api.toApiError(e)));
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
    try {
      list = await api.recentRepos();
    } catch {
      return false;
    }
    this.recents = list;
    if (this.summary || this.opening) return false;
    const last = list.find((r) => r.exists);
    return last ? this.open(last.path, { silent: true }) : false;
  }

  /** Forgets a recent entry (any entry, a missing folder included). */
  async removeRecent(path: string): Promise<void> {
    try {
      await api.removeRecent(path);
    } catch (e) {
      toasts.error(e);
    }
    await this.loadRecents();
  }

  /**
   * For an operation that starts now. `isOpen`: its repository is still the
   * open one. `say`: what to tell the person about it, with the name of its
   * repository once another one is open.
   */
  here(): { isOpen: () => boolean; say: (text: string) => string } {
    const { opened } = this;
    const name = this.summary?.name;
    const isOpen = () => opened === this.opened;
    return { isOpen, say: (text) => (isOpen() ? text : `${name}: ${text}`) };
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
    this.opened++;
    this.summary = null;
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
    } catch {
      if (opened !== this.opened) return;
      // Ahead/behind is decoration; the status call reports real problems.
      this.head = null;
    }
  }
}

export const repo = new RepoStore();
