import * as api from "../api";
import { route } from "../route.svelte";
import type { BranchView, RecentEntry, RepoSummary } from "../types";
import { toasts } from "./toast.svelte";

type OpenListener = (summary: RepoSummary | null) => void;

/** The open repository, its head branch and the recents list. */
class RepoStore {
  summary = $state<RepoSummary | null>(null);
  recents = $state<RecentEntry[]>([]);
  head = $state<BranchView | null>(null);
  opening = $state(false);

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

  /** Opens `path`; true on success. Errors are shown as a toast. */
  async open(path: string): Promise<boolean> {
    const seq = ++this.openSeq;
    this.opening = true;
    try {
      const summary = await api.openRepo(path);
      // A newer open started meanwhile: the backend already switched to it.
      if (seq !== this.openSeq) return false;
      this.summary = summary;
      this.head = null;
      for (const w of summary.warnings) toasts.info(w.message);
      for (const l of this.listeners) l(summary);
      void this.loadRecents();
      void this.refreshHead();
      return true;
    } catch (e) {
      if (seq === this.openSeq) toasts.error(e);
      return false;
    } finally {
      if (seq === this.openSeq) this.opening = false;
    }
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
    this.summary = null;
    this.head = null;
    this.opening = false;
    for (const l of this.listeners) l(null);
  }

  /** Reloads the head branch (ahead/behind) after commits and syncs. */
  async refreshHead(): Promise<void> {
    if (!this.summary) return;
    const root = this.summary.root;
    try {
      const branches = await api.listBranches();
      if (this.summary?.root !== root) return;
      this.head = branches.find((b) => b.isHead) ?? null;
      // A switch (here or outside the app) moves the branch shown everywhere.
      const branch = this.head?.name ?? null;
      if (this.summary.branch !== branch) this.summary = { ...this.summary, branch };
    } catch {
      // Ahead/behind is decoration; the status call reports real problems.
      this.head = null;
    }
  }
}

export const repo = new RepoStore();
