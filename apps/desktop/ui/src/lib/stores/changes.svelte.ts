import * as api from "../api";
import type { ChangeEntry, FileDiff, Side, StatusView } from "../types";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

export interface Selection {
  path: string;
  side: Side;
}

/** Debounce for the backend's `repo-changed` event. */
export const REPO_CHANGED_DEBOUNCE_MS = 250;

const keyOf = (s: Selection) => `${s.side}:${s.path}`;
const signature = (e: ChangeEntry) => `${e.staged}|${e.unstaged}|${e.conflicted}|${e.renamedFrom}`;

function matches(e: ChangeEntry, filter: string): boolean {
  return !filter || e.path.toLowerCase().includes(filter.toLowerCase());
}

/** Status of the open repository, the selection and its diff. */
class ChangesStore {
  view = $state<StatusView | null>(null);
  loading = $state(false);
  /** The first status failed: shown in place with Retry, not as a skeleton. */
  error = $state<string | null>(null);
  filter = $state("");
  selected = $state<Selection | null>(null);
  diff = $state<FileDiff | null>(null);
  diffLoading = $state(false);
  /** The current diff was requested with `full: true`. */
  diffFull = $state(false);
  /** Stage/unstage/discard in flight. */
  busy = $state(false);
  committing = $state(false);

  staged = $derived(
    (this.view?.entries ?? []).filter((e) => e.staged !== null && matches(e, this.filter)),
  );
  unstaged = $derived(
    (this.view?.entries ?? []).filter(
      (e) => (e.unstaged !== null || e.conflicted) && matches(e, this.filter),
    ),
  );
  /** Total staged entries, ignoring the filter (what a commit takes). */
  stagedTotal = $derived((this.view?.entries ?? []).filter((e) => e.staged !== null).length);
  total = $derived(this.view?.entries.length ?? 0);

  /** Highest generation accepted for the current root. */
  private generation = 0;
  private statusSeq = 0;
  private diffSeq = 0;
  private debounce: ReturnType<typeof setTimeout> | null = null;
  private unlisten: (() => void) | null = null;
  /** Entry state when the user asked for the full diff of the selection. */
  private fullFor: { key: string; sig: string } | null = null;

  constructor() {
    repo.onOpen((summary) => {
      this.reset();
      if (summary) void this.refresh();
    });
    // A repository opened before this store existed still gets its status.
    if (repo.summary) void this.refresh();
  }

  /** Selectable rows in display order: staged section, then changes. */
  rows(): Selection[] {
    return [
      ...this.staged.map((e) => ({ path: e.path, side: "staged" as const })),
      ...this.unstaged.map((e) => ({ path: e.path, side: "unstaged" as const })),
    ];
  }

  entry(sel: Selection | null): ChangeEntry | undefined {
    if (!sel) return undefined;
    return (sel.side === "staged" ? this.staged : this.unstaged).find((e) => e.path === sel.path);
  }

  reset(): void {
    this.view = null;
    this.generation = 0;
    this.statusSeq++;
    this.diffSeq++;
    this.selected = null;
    this.diff = null;
    this.diffFull = false;
    this.fullFor = null;
    this.loading = false;
    this.error = null;
  }

  /**
   * Takes `view` if it belongs to the open repository and is not older than
   * one already shown (a status from before a repo switch is dropped).
   */
  accept(view: StatusView): boolean {
    const root = repo.summary?.root;
    if (!root || view.root !== root) return false;
    if (view.generation < this.generation) return false;
    this.generation = view.generation;
    this.view = view;
    return true;
  }

  async refresh(): Promise<void> {
    if (!repo.summary) return;
    const seq = ++this.statusSeq;
    this.loading = true;
    try {
      const view = await api.getStatus();
      if (seq !== this.statusSeq) return;
      if (!this.accept(view)) return;
      this.error = null;
      this.reconcileSelection();
      this.reloadDiffAfterRefresh();
    } catch (e) {
      if (seq !== this.statusSeq) return;
      if (this.view) toasts.error(e);
      else this.error = (e as { message?: string }).message ?? String(e);
    } finally {
      if (seq === this.statusSeq) this.loading = false;
    }
  }

  /** Subscribes to `repo-changed` once; refreshes 250 ms after the last one. */
  async startWatching(): Promise<void> {
    if (this.unlisten) return;
    this.unlisten = () => {};
    try {
      this.unlisten = await api.onRepoChanged(() => this.scheduleRefresh());
    } catch (e) {
      this.unlisten = null;
      toasts.error(e);
    }
  }

  /** Drops the `repo-changed` subscription (App teardown). */
  stopWatching(): void {
    if (this.debounce) clearTimeout(this.debounce);
    this.debounce = null;
    const off = this.unlisten;
    this.unlisten = null;
    off?.();
  }

  scheduleRefresh(): void {
    if (this.debounce) clearTimeout(this.debounce);
    this.debounce = setTimeout(() => {
      this.debounce = null;
      void this.refresh();
    }, REPO_CHANGED_DEBOUNCE_MS);
  }

  select(sel: Selection | null): void {
    const same = sel && this.selected && sel.path === this.selected.path && sel.side === this.selected.side;
    this.selected = sel;
    if (!same) {
      this.diff = null;
      this.diffFull = false;
      void this.loadDiff(false);
    }
  }

  /** Moves the selection by `delta` rows; returns the new selection. */
  move(delta: number): Selection | null {
    const rows = this.rows();
    if (rows.length === 0) return null;
    const at = this.selected
      ? rows.findIndex((r) => r.path === this.selected!.path && r.side === this.selected!.side)
      : -1;
    const next = rows[Math.min(rows.length - 1, Math.max(0, at < 0 ? 0 : at + delta))];
    this.select(next);
    return next;
  }

  async loadDiff(full: boolean): Promise<void> {
    const sel = this.selected;
    const seq = ++this.diffSeq;
    if (!sel) {
      this.diff = null;
      this.diffLoading = false;
      return;
    }
    this.diffLoading = true;
    try {
      const diff = await api.fileDiff(sel.path, sel.side === "staged", full);
      if (seq !== this.diffSeq) return;
      this.diff = diff;
      this.diffFull = full;
    } catch (e) {
      if (seq !== this.diffSeq) return;
      this.diff = null;
      toasts.error(e);
    } finally {
      if (seq === this.diffSeq) this.diffLoading = false;
    }
  }

  showFullDiff(): Promise<void> {
    const sel = this.selected;
    const e = this.entry(sel);
    this.fullFor = sel && e ? { key: keyOf(sel), sig: signature(e) } : null;
    return this.loadDiff(true);
  }

  /**
   * After a status refresh: an unlimited diff the user asked for is kept
   * while its entry is unchanged (no re-fetch of a huge diff on every
   * repo-changed); otherwise the diff reloads capped.
   */
  private reloadDiffAfterRefresh(): void {
    const sel = this.selected;
    const e = this.entry(sel);
    const keepFull =
      !!sel && !!e && this.diffFull && this.fullFor?.key === keyOf(sel) && this.fullFor.sig === signature(e);
    if (keepFull) return;
    this.fullFor = null;
    void this.loadDiff(false);
  }

  stage(paths: string[]): Promise<void> {
    return this.mutate(() => api.stagePaths(paths));
  }

  unstage(paths: string[]): Promise<void> {
    return this.mutate(() => api.unstagePaths(paths));
  }

  discard(paths: string[]): Promise<void> {
    return this.mutate(() => api.discardPaths(paths));
  }

  /** Stages or unstages one row depending on its side. */
  toggle(sel: Selection): Promise<void> {
    return sel.side === "staged" ? this.unstage([sel.path]) : this.stage([sel.path]);
  }

  /** Commits the index; true on success. */
  async commit(message: string): Promise<boolean> {
    if (this.committing) return false;
    this.committing = true;
    try {
      const id = await api.commit(message);
      toasts.success(`Committed ${id.slice(0, 7)} to ${repo.summary?.branch ?? "detached HEAD"}`);
      return true;
    } catch (e) {
      toasts.error(e);
      return false;
    } finally {
      this.committing = false;
      await this.refresh();
      void repo.refreshHead();
    }
  }

  private async mutate(action: () => Promise<unknown>): Promise<void> {
    this.busy = true;
    try {
      await action();
    } catch (e) {
      toasts.error(e);
    } finally {
      this.busy = false;
      await this.refresh();
    }
  }

  /** Keeps the selection on the same file (following it across sections). */
  private reconcileSelection(): void {
    const sel = this.selected;
    if (sel) {
      if (this.entry(sel)) return;
      const other: Selection = { path: sel.path, side: sel.side === "staged" ? "unstaged" : "staged" };
      if (this.entry(other)) {
        this.selected = other;
        return;
      }
    }
    // Nothing selected yet, or the file is gone: prefer the first change.
    const first = this.unstaged[0] ?? this.staged[0];
    this.selected = first
      ? { path: first.path, side: this.unstaged[0] ? "unstaged" : "staged" }
      : null;
    this.diffFull = false;
  }
}

export const changes = new ChangesStore();
