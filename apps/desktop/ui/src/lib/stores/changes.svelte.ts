import * as api from "../api";
import { shortId } from "../format";
import { friendly, friendlyMessage } from "../messages";
import type { AffectedFile, ChangeEntry, FileDiff, Side, StatusView } from "../types";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

export interface Selection {
  path: string;
  side: Side;
}

/** Debounce for the backend's `repo-changed` event. */
export const REPO_CHANGED_DEBOUNCE_MS = 250;

const keyOf = (s: Selection) => `${s.side}:${s.path}`;
/** Changes whenever the diff could: letters, the HEAD and index blobs, or a stat of the worktree file. */
const signature = (e: ChangeEntry) =>
  `${e.staged}|${e.unstaged}|${e.conflicted}|${e.renamedFrom}|${e.headOid}|${e.indexOid}|${e.worktreeStamp}`;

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
  /** Files left by a switch or pull that did not finish, by path. */
  leftOver = $derived(new Map((this.view?.unfinished?.files ?? []).map((f) => [f.path, f])));
  /** How many of them a commit would contain, ignoring the filter. */
  stagedLeftOver = $derived(
    (this.view?.entries ?? []).filter((e) => e.staged !== null && this.leftOver.has(e.path)).length,
  );
  total = $derived(this.view?.entries.length ?? 0);
  /** Files with conflicts among `unstaged`. */
  conflicts = $derived(this.unstaged.filter((e) => e.conflicted).length);

  /** Highest generation accepted for the current root. */
  private generation = 0;
  /** Bumped by `reset`: status results of an earlier repository are dropped. */
  private epoch = 0;
  /** Stamp of the latest status request ("requested-at"; grows per request). */
  private requested = 0;
  /** Stamp of the newest status result shown; an older one finishing later is dropped. */
  private acceptedAt = 0;
  /** The status request in flight, and the one follow-up queued behind it. */
  private running: Promise<void> | null = null;
  private queued: Promise<void> | null = null;
  /** Stage/unstage/discard run one after another, in the order asked. */
  private mutations: Promise<void> = Promise.resolve();
  private pendingMutations = 0;
  private diffSeq = 0;
  private debounce: ReturnType<typeof setTimeout> | null = null;
  private unlisten: (() => void) | null = null;
  private changeListeners: (() => void)[] = [];
  /**
   * The latest diff requested (in flight or shown): which entry, its
   * signature then, and whether it was the full diff. A refresh keeps a full
   * request for an unchanged entry even before it has arrived.
   */
  private diffWanted: { key: string; sig: string; full: boolean } | null = null;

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
    toasts.dismissLeftFiles();
    this.view = null;
    this.generation = 0;
    this.epoch++;
    this.acceptedAt = 0;
    this.running = null;
    this.queued = null;
    this.diffSeq++;
    this.selected = null;
    this.diff = null;
    this.diffFull = false;
    this.diffWanted = null;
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

  /**
   * Reloads the status. Single-flight like the backend: while one request
   * runs, every further call shares ONE follow-up request that starts after
   * it, so continuous watcher events can never starve the list (a slow
   * status is still shown when it returns), and two status requests of this
   * store never overlap. Resolves once a status requested after this call
   * has been handled.
   */
  refresh(): Promise<void> {
    if (!repo.summary) return Promise.resolve();
    if (!this.running) return this.startStatus();
    if (!this.queued) {
      const epoch = this.epoch;
      const queued = this.running.then(() => {
        if (this.queued === queued) this.queued = null;
        if (epoch !== this.epoch || !repo.summary) return;
        return this.startStatus();
      });
      this.queued = queued;
    }
    return this.queued;
  }

  private startStatus(): Promise<void> {
    const run: Promise<void> = this.fetchStatus().finally(() => {
      if (this.running === run) this.running = null;
      if (!this.running && !this.queued) this.loading = false;
    });
    this.running = run;
    return run;
  }

  /**
   * One `get_status`. A result is dropped only when it belongs to an earlier
   * repository or a result requested after it was already shown.
   */
  private async fetchStatus(): Promise<void> {
    const epoch = this.epoch;
    const at = ++this.requested;
    const shownBefore = toasts.mark();
    this.loading = true;
    const stale = () => epoch !== this.epoch || at < this.acceptedAt;
    try {
      const view = await api.getStatus();
      if (stale() || !this.accept(view)) return;
      this.acceptedAt = at;
      this.error = null;
      toasts.filesChecked(shownBefore, view.unfinished !== null || view.unfinishedError !== null);
      this.reconcileSelection();
      this.reloadDiffAfterRefresh();
    } catch (e) {
      if (stale()) return;
      // Status refreshes are mostly watcher-driven: repeats are de-duplicated.
      if (this.view) toasts.error(e, { background: true });
      else this.error = (e as { message?: string }).message ?? String(e);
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
      toasts.error(e, { background: true });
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

  /**
   * Also called after each debounced `repo-changed` (a commit or switch made
   * outside the app moves the head, branches and history too). Returns an
   * unsubscribe.
   */
  onExternalChange(listener: () => void): () => void {
    this.changeListeners.push(listener);
    return () => {
      this.changeListeners = this.changeListeners.filter((l) => l !== listener);
    };
  }

  scheduleRefresh(): void {
    if (this.debounce) clearTimeout(this.debounce);
    this.debounce = setTimeout(() => {
      this.debounce = null;
      void this.refresh();
      for (const l of this.changeListeners) l();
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

  /** `background`: a reload after a status refresh, not the user's selection. */
  async loadDiff(full: boolean, background = false): Promise<void> {
    const sel = this.selected;
    const seq = ++this.diffSeq;
    if (!sel) {
      this.diff = null;
      this.diffWanted = null;
      this.diffLoading = false;
      return;
    }
    const e = this.entry(sel);
    const loadedFor = e ? { key: keyOf(sel), sig: signature(e) } : null;
    this.diffWanted = loadedFor ? { ...loadedFor, full } : null;
    // A background reload swaps the content in place: no busy flicker.
    if (!background) this.diffLoading = true;
    try {
      const diff = await api.fileDiff(sel.path, sel.side === "staged", full);
      if (seq !== this.diffSeq) return;
      this.diff = diff;
      this.diffFull = full;
    } catch (e) {
      if (seq !== this.diffSeq) return;
      this.diff = null;
      this.diffWanted = null;
      toasts.error(e, { background });
    } finally {
      if (seq === this.diffSeq) this.diffLoading = false;
    }
  }

  showFullDiff(): Promise<void> {
    return this.loadDiff(true);
  }

  /**
   * After a status refresh (R12): the capped diff is cheap, so it always
   * reloads and is never stale. A full diff the user asked for (shown or
   * still loading) is kept only while the entry's signature (letters, HEAD
   * and index oids, worktree mtime+size) is unchanged; any edit, even one
   * that keeps the letter `M`, reloads capped.
   */
  private reloadDiffAfterRefresh(): void {
    const sel = this.selected;
    const e = this.entry(sel);
    const wanted = this.diffWanted;
    // The full diff shown, or still loading, for this unchanged entry.
    const keepFull = !!sel && !!e && !!wanted?.full && wanted.key === keyOf(sel) && wanted.sig === signature(e);
    if (keepFull) return;
    void this.loadDiff(false, true);
  }

  stage(paths: string[]): Promise<void> {
    return this.mutate(() => api.stagePaths(paths));
  }

  /**
   * "Stage all": staging a file with conflicts would mark it as resolved, so
   * those stay out, also one the backend finds only now, and that is said. So
   * do repositories inside this one, which git refuses together with the rest,
   * and files left over by a switch or pull that did not finish.
   */
  stageAll(entries: ChangeEntry[]): Promise<void> {
    return this.mutate(async () => {
      const paths = entries.filter((e) => !e.conflicted).map((e) => e.path);
      const found = paths.length > 0 ? await api.stageAll(paths) : { conflicts: [], nested: [], leftOver: [] };
      const left = entries.length - paths.length + found.conflicts.length;
      if (left > 0) {
        toasts.info(
          left === 1
            ? "Left out 1 file with conflicts. Resolve it, then stage it on its own."
            : `Left out ${left} files with conflicts. Resolve them, then stage each on its own.`,
        );
      }
      if (found.leftOver.length > 0) {
        toasts.info(
          found.leftOver.length === 1
            ? "Left out 1 file left over by a switch or pull. Put it in order first."
            : `Left out ${found.leftOver.length} files left over by a switch or pull. Put them in order first.`,
        );
      }
      if (found.nested.length === 1) {
        toasts.info(`Left out ${found.nested[0]}: that folder is a Git repository of its own.`);
      } else if (found.nested.length > 1) {
        toasts.info(`Left out ${found.nested.length} folders that are Git repositories of their own.`);
      }
    });
  }

  unstage(paths: string[]): Promise<void> {
    return this.mutate(() => api.unstagePaths(paths));
  }

  discard(paths: string[]): Promise<void> {
    return this.mutate(() => api.discardPaths(paths));
  }

  /** Restores left-over files; the backend keeps any that changed since. */
  restoreLeftOver(paths: string[]): Promise<void> {
    return this.mutate(async () => {
      const kept = (await api.restoreLeftOver(paths)).length;
      if (kept > 0) toasts.info(`Kept ${kept} ${kept === 1 ? "file" : "files"} that changed since or ${kept === 1 ? "is" : "are"} staged.`);
    });
  }

  /** Stages or unstages one row depending on its side. */
  toggle(sel: Selection): Promise<void> {
    return sel.side === "staged" ? this.unstage([sel.path]) : this.stage([sel.path]);
  }

  /**
   * Commits the index; true on success. When the commit would contain files
   * left over by a switch or pull, `confirm` is asked first.
   */
  async commit(message: string, confirm?: (files: AffectedFile[]) => Promise<boolean>): Promise<boolean> {
    if (this.committing) return false;
    const here = repo.here();
    const branch = repo.summary?.branch;
    this.committing = true;
    try {
      let id: string;
      try {
        id = await api.commit(message);
      } catch (e) {
        const err = api.toApiError(e);
        if (err.kind !== "left_over_staged" || !confirm || !here.isOpen()) throw err;
        if (!(await confirm(err.files)) || !here.isOpen()) return false;
        id = await api.commit(message, true);
      }
      const done = `Committed ${shortId(id)}`;
      toasts.success(here.say(branch ? `${done} to ${branch}` : `${done}. It belongs to no branch yet.`));
      return true;
    } catch (e) {
      toasts.error({ message: here.say(friendlyMessage(api.toApiError(e))) });
      return false;
    } finally {
      this.committing = false;
      await this.refresh();
      void repo.refreshHead();
    }
  }

  /**
   * Runs index operations strictly one after another, in the order they were
   * asked (a quick Space-Space never sends two concurrent `git add`/`reset`),
   * then refreshes. One still waiting when another repository opens is dropped:
   * its paths are not files of that one. `busy` stays true until the queue is empty.
   */
  private async mutate(action: () => Promise<unknown>): Promise<void> {
    const here = repo.here();
    this.pendingMutations++;
    this.busy = true;
    const previous = this.mutations;
    let done!: () => void;
    this.mutations = new Promise<void>((r) => (done = r));
    try {
      await previous;
      if (here.isOpen()) await action();
    } catch (e) {
      toasts.error(here.isOpen() ? friendly(api.toApiError(e)) : { message: here.say(friendlyMessage(api.toApiError(e))) });
    } finally {
      done();
      if (--this.pendingMutations === 0) this.busy = false;
    }
    await this.refresh();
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
