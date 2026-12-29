import { view } from "../view.svelte";
import * as api from "../api";
import { byFolder, filesIn, type FolderRow } from "../folders";
import { shortId } from "../format";
import type { AffectedFile, ChangeEntry, CommitWarning, DiffLine, FileDiff, IgnoreRule, IgnoreTarget, LinesTo, Replaced, Side, StatusView, Suspect } from "../types";
import { drafts } from "./drafts.svelte";
import { elsewhere } from "./elsewhere.svelte";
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

/** What to look for in the paths: also a path as Explorer copies it, whole and in quotes. */
function needle(filter: string): string {
  const text = (s: string) => s.replaceAll("\\", "/").toLowerCase();
  const wanted = text(filter.trim().replace(/^"(.*)"$/, "$1"));
  const root = `${text(repo.summary?.root ?? "").replace(/\/$/, "")}/`;
  return root !== "/" && wanted.startsWith(root) ? wanted.slice(root.length) : wanted;
}

/** Status of the open repository, the selection and its diff. */
class ChangesStore {
  view = $state<StatusView | null>(null);
  loading = $state(false);
  /** The first status failed: shown in place with Try again, not as a skeleton. */
  error = $state<string | null>(null);
  filter = $state("");
  selected = $state<Selection | null>(null);
  /** Paths marked together with `selected`, in its section. */
  private marked = $state<string[]>([]);
  /** Where a selection with Shift starts. */
  private anchor: string | null = null;
  diff = $state<FileDiff | null>(null);
  diffLoading = $state(false);
  /** The current diff was requested with `full: true`. */
  diffFull = $state(false);
  /** The last read of the selected file's diff failed. */
  diffFailed = $state(false);
  /** Stage/unstage/discard in flight. */
  busy = $state(false);
  committing = $state(false);
  /** The commit made here last, while it can be taken back. */
  last = $state<{ id: string; summary: string } | null>(null);
  /** A solved conflict whose two versions are shown again. */
  choosing = $state<string | null>(null);
  /** An ignore rule was added, and `by` still shows the file. */
  shownAgain = $state.raw<{ by: IgnoreRule; undo: (() => void) | null } | null>(null);
  /** Files with a conflict, whatever the filter shows. */
  openConflicts = $derived((this.view?.entries ?? []).filter((e) => e.conflicted).length);
  private suspected = $state<Suspect[]>([]);
  /** What the person may regret about the staged files. */
  warnings = $state<CommitWarning[]>([]);
  /** Staged contents that the person said hold no password. */
  private fine = $state<string[]>([]);
  /** What could not be looked at in the staged files: no warning does not mean that all is well then. */
  unchecked = $state.raw<("passwords" | "files")[]>([]);
  /** The staged contents that `suspected` is about. */
  private searched = "";

  private wanted = $derived(needle(this.filter));
  staged = $derived(this.inOrder((this.view?.entries ?? []).filter((e) => e.staged !== null && this.matches(e))));
  unstaged = $derived(
    this.inOrder((this.view?.entries ?? []).filter((e) => (e.unstaged !== null || e.conflicted) && this.matches(e))),
  );
  /** Folders and groups that the person opened or closed: not as they are at first. */
  private turned = $state<string[]>([]);
  /** The rows of both sections grouped by folder; `null` when they are not. */
  grouped = $derived.by<Record<Side, FolderRow[]> | null>(() => {
    if (!view.folders) return null;
    const rows = (side: Side) => byFolder(this[side], (key, isActors) => this.isOpen(side, key, isActors));
    return { staged: rows("staged"), unstaged: rows("unstaged") };
  });
  /** Staged files that look as if they hold a password, without those the person said are fine. */
  suspects = $derived(this.suspected.filter((s) => !this.fine.includes(this.contentOf(s.path))));

  /** Levels of which only a part is staged, with the files that stay behind. */
  halfLevels = $derived.by<{ level: string; left: string[] }[]>(() => {
    const levels = new Map<string, { staged: number; left: string[] }>();
    for (const e of this.view?.entries ?? []) {
      if (!e.level) continue;
      const of = levels.get(e.level) ?? { staged: 0, left: [] };
      if (e.staged !== null) of.staged++;
      if (e.unstaged !== null && !e.conflicted) of.left.push(e.path);
      levels.set(e.level, of);
    }
    return [...levels]
      .filter(([level, of]) => of.staged > 0 && of.left.length > 0 && !this.wholeEnough.includes(level))
      .map(([level, { left }]) => ({ level, left }));
  });

  /** The person leaves the rest of these levels out of this commit. */
  private wholeEnough = $state<string[]>([]);

  leaveHalf(level: string): void {
    this.wholeEnough = [...this.wholeEnough, level];
  }

  /** The files selected together, in the order shown; empty while it is only one. */
  several = $derived.by<ChangeEntry[]>(() => {
    if (!this.selected || this.marked.length < 2) return [];
    const found = this[this.selected.side].filter((e) => this.marked.includes(e.path));
    return found.length > 1 ? found : [];
  });

  /** Total staged entries, ignoring the filter (what a commit takes). */
  stagedTotal = $derived((this.view?.entries ?? []).filter((e) => e.staged !== null).length);
  /** Files left by a switch or pull that did not finish, by path. */
  leftOver = $derived(new Map((this.view?.unfinished?.files ?? []).map((f) => [f.path, f])));
  /** How many of them a commit would contain, ignoring the filter. */
  stagedLeftOver = $derived(
    (this.view?.entries ?? []).filter((e) => e.staged !== null && this.leftOver.has(e.path)).length,
  );
  /** A killed git left `index.lock`: it refuses to stage, commit, pull or switch until that is gone. */
  gitLocked = $derived(this.view?.unfinished?.indexLockLeft === true);
  total = $derived(this.view?.entries.length ?? 0);
  /** Files with conflicts among `unstaged`. */
  conflicts = $derived(this.unstaged.filter((e) => e.conflicted).length);

  /** Changes that are not staged, also those that the filter hides. */
  unstagedTotal = $derived((this.view?.entries ?? []).filter((e) => e.unstaged !== null || e.conflicted).length);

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
  /** The file being staged or unstaged by itself, and its section as it was: the mark goes on from there. */
  private leaving: { from: Selection; paths: string[] } | null = null;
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

  private inOrder(entries: ChangeEntry[]): ChangeEntry[] {
    return view.folders ? filesIn(byFolder(entries, () => true)) : entries;
  }

  private foldKey(side: Side, key: string): string {
    // What the filter finds is shown, also in a folder that is closed otherwise.
    return `${side}:${this.wanted}:${key}`;
  }

  private isOpen(side: Side, key: string, isActors: boolean): boolean {
    const first = !isActors || this.wanted !== "";
    return this.turned.includes(this.foldKey(side, key)) ? !first : first;
  }

  /** Opens or closes a folder. */
  turn(side: Side, key: string): void {
    const which = this.foldKey(side, key);
    this.turned = this.turned.includes(which) ? this.turned.filter((k) => k !== which) : [...this.turned, which];
  }

  /** The files of a section without those in closed folders. */
  private seen(side: Side): ChangeEntry[] {
    return this.grouped ? filesIn(this.grouped[side]) : this[side];
  }

  private matches(e: ChangeEntry): boolean {
    return e.path.toLowerCase().includes(this.wanted);
  }

  /** Selectable rows in display order: staged section, then changes. */
  rows(): Selection[] {
    return [
      ...this.seen("staged").map((e) => ({ path: e.path, side: "staged" as const })),
      ...this.seen("unstaged").map((e) => ({ path: e.path, side: "unstaged" as const })),
    ];
  }

  entry(sel: Selection | null): ChangeEntry | undefined {
    if (!sel) return undefined;
    return (sel.side === "staged" ? this.staged : this.unstaged).find((e) => e.path === sel.path);
  }

  reset(): void {
    toasts.dismissLeftFiles();
    toasts.dropUndo();
    this.choosing = null;
    this.shownAgain = null;
    this.last = null;
    this.view = null;
    this.suspected = [];
    this.warnings = [];
    this.unchecked = [];
    this.wholeEnough = [];
    this.searched = "";
    this.filter = "";
    this.turned = [];
    this.epoch++;
    this.acceptedAt = 0;
    this.running = null;
    this.queued = null;
    this.diffSeq++;
    this.selected = null;
    this.marked = [];
    this.anchor = null;
    this.leaving = null;
    this.diff = null;
    this.diffFull = false;
    this.diffWanted = null;
    this.loading = false;
    this.error = null;
    // Operations of the repository before end on their own.
    this.mutations = Promise.resolve();
    this.pendingMutations = 0;
    this.busy = false;
    this.committing = false;
    if (this.debounce) clearTimeout(this.debounce);
    this.debounce = null;
  }

  /** Takes `view` if it belongs to the open repository (this open of it). */
  accept(view: StatusView): boolean {
    if (view.generation !== repo.summary?.generation || view.root !== repo.summary.root) return false;
    this.view = view;
    void this.searchSecrets();
    return true;
  }

  private contentOf(path: string): string {
    return `${path}:${this.view?.entries.find((e) => e.path === path)?.indexOid}`;
  }

  /** Looks at the staged files again, only when one of them changed or the last look failed. */
  async searchSecrets(): Promise<void> {
    const staged = (this.view?.entries ?? []).filter((e) => e.staged !== null && e.staged !== "D");
    const wanted = staged.map((e) => `${e.path}:${e.indexOid}`).join("\n");
    if (wanted === this.searched) return;
    this.searched = wanted;
    this.suspected = [];
    this.warnings = [];
    if (!wanted) {
      this.unchecked = [];
      return;
    }
    const [suspected, warnings] = await Promise.allSettled([api.stagedSecrets(), api.stagedWarnings()]);
    if (this.searched !== wanted) return;
    if (suspected.status === "fulfilled") this.suspected = suspected.value;
    if (warnings.status === "fulfilled") this.warnings = warnings.value;
    this.unchecked = [
      ...(suspected.status === "rejected" ? (["passwords"] as const) : []),
      ...(warnings.status === "rejected" ? (["files"] as const) : []),
    ];
    if (this.unchecked.length > 0) this.searched = "";
  }

  /** The person looked at the file: quiet until its staged content changes. */
  itIsFine(path: string): void {
    this.fine = [...this.fine, this.contentOf(path)];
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
      void this.checkLast();
    } catch (e) {
      if (stale() || api.isRefused(e)) return;
      // Status refreshes are mostly watcher-driven: repeats are de-duplicated.
      if (this.view) toasts.error(e, { background: true });
      else this.error = (e as { message?: string }).message ?? String(e);
    }
  }

  /** Pushed, or not the last one any more: no Undo then. */
  private async checkLast(): Promise<void> {
    const last = this.last;
    if (!last) return;
    const can = await api.canUndoCommit(last.id).catch(() => false);
    if (!can && this.last === last) this.last = null;
  }

  /** Takes the last commit back. Its files are staged again. */
  async undoCommit(): Promise<void> {
    const last = this.last;
    const root = repo.summary?.root;
    if (!last || root === undefined) return;
    toasts.dropUndo();
    await this.mutate(async () => {
      const message = await api.undoCommit(last.id);
      if (this.last === last) this.last = null;
      const draft = drafts.of(root);
      if (draft.summary.trim() || draft.description.trim()) return;
      const [summary, ...rest] = message.split("\n");
      draft.summary = summary;
      draft.description = rest.join("\n").trim();
      draft.typed();
    });
    void repo.refreshHead();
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
    this.anchor = sel?.path ?? null;
    this.lead(sel, sel ? [sel.path] : []);
  }

  /** Adds a file to the selected ones, or takes it away. */
  toggleMark(sel: Selection): void {
    if (this.selected?.side !== sel.side) return this.select(sel);
    const before = this.several.length > 0 ? this.several.map((e) => e.path) : [this.selected.path];
    this.anchor = sel.path;
    if (!before.includes(sel.path)) return this.lead(sel, [...before, sel.path]);
    const left = before.filter((p) => p !== sel.path);
    if (left.length > 0) this.lead({ path: left.at(-1)!, side: sel.side }, left);
  }

  /** Selects everything from where the selection started to `sel`. */
  extendTo(sel: Selection): void {
    const paths = this.seen(sel.side).map((e) => e.path);
    const from = this.selected?.side === sel.side ? paths.indexOf(this.anchor ?? this.selected.path) : -1;
    const to = paths.indexOf(sel.path);
    if (from < 0 || to < 0) return this.select(sel);
    this.lead(sel, paths.slice(Math.min(from, to), Math.max(from, to) + 1));
  }

  /** Like `move`, but takes along what lies between, and stays in the section. */
  extend(delta: number): Selection | null {
    const sel = this.selected;
    if (!sel) return this.move(delta);
    const paths = this.seen(sel.side).map((e) => e.path);
    const at = paths.indexOf(sel.path);
    if (at < 0) return this.move(delta);
    this.extendTo({ path: paths[Math.min(paths.length - 1, Math.max(0, at + delta))], side: sel.side });
    return this.selected;
  }

  /** Every file of the section with the selected one. */
  selectSection(): void {
    if (this.selected) this.lead(this.selected, this[this.selected.side].map((e) => e.path));
  }

  private lead(sel: Selection | null, marked: string[]): void {
    const same =
      sel &&
      this.selected &&
      sel.path === this.selected.path &&
      sel.side === this.selected.side &&
      (this.several.length > 0) === (marked.length > 1);
    this.selected = sel;
    this.marked = marked;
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
    if (!background) this.diffFailed = false;
    if (!sel) {
      this.diff = null;
      this.diffWanted = null;
      this.diffLoading = false;
      return;
    }
    const e = this.entry(sel);
    // Several files are named, not shown.
    if (this.several.length > 0) {
      this.diff = null;
      this.diffWanted = null;
      this.diffLoading = false;
      return;
    }
    // git describes a conflict in a form of its own, which is no diff of two versions.
    if (e?.conflicted) {
      this.diff = null;
      this.diffWanted = null;
      this.diffLoading = false;
      return;
    }
    const loadedFor = e ? { key: keyOf(sel), sig: signature(e) } : null;
    this.diffWanted = loadedFor ? { ...loadedFor, full } : null;
    // A background reload swaps the content in place: no busy flicker.
    if (!background) this.diffLoading = true;
    try {
      const diff = await api.fileDiff(sel.path, sel.side === "staged", full, view.ignoreSpaces);
      if (seq !== this.diffSeq) return;
      this.diff = diff;
      this.diffFailed = false;
      this.diffFull = full;
    } catch (e) {
      if (seq !== this.diffSeq || api.isRefused(e)) return;
      this.diff = null;
      this.diffFailed = true;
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

  async stage(paths: string[]): Promise<void> {
    const may = this.mayStage(paths);
    if (may !== true && !(await may)) return;
    return this.mutate(async () => this.offerStaged(await api.stagePaths(paths)));
  }

  /**
   * A merge brings the newer versions in itself, so nothing is asked in one.
   * `true` comes at once: a wait would let a later unstage go first.
   */
  private mayStage(paths: string[]): true | Promise<boolean> {
    return this.view?.merging ? true : elsewhere.mayStage(paths);
  }

  /** The replaced versions may exist nowhere else. */
  private offerStaged(files: Replaced[], what = "Replaced the staged version of"): void {
    if (files.length === 0) return;
    const count = files.length === 1 ? "1 file" : `${files.length.toLocaleString("en")} files`;
    toasts.undoBriefly(`${what} ${count}.`, () => {
      void this.mutate(async () => {
        const left = await api.undoStage(files);
        if (left.length === 1) toasts.info("Left 1 file as it is: another version is staged by now.");
        else if (left.length > 1) toasts.info(`Left ${left.length} files as they are: other versions are staged by now.`);
      });
    });
  }

  /**
   * "Stage all": staging a file with conflicts would mark it as resolved, so
   * those stay out, also one the backend finds only now, and that is said. So
   * do repositories inside this one, which git refuses together with the rest,
   * and files left over by a switch or pull that did not finish.
   */
  async stageAll(entries: ChangeEntry[]): Promise<void> {
    const may = this.mayStage(entries.filter((e) => !e.conflicted).map((e) => e.path));
    if (may !== true && !(await may)) return;
    return this.mutate(async () => {
      const paths = entries.filter((e) => !e.conflicted).map((e) => e.path);
      const found = paths.length > 0 ? await api.stageAll(paths) : { conflicts: [], nested: [], leftOver: [], replaced: [] };
      this.offerStaged(found.replaced);
      const left = entries.length - paths.length + found.conflicts.length;
      if (left > 0) {
        toasts.info(
          left === 1
            ? "Left out 1 file with conflicts. Resolve it, then mark it as resolved."
            : `Left out ${left} files with conflicts. Resolve them, then mark each as resolved.`,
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
    return this.mutate(async () => this.offerStaged(await api.unstagePaths(paths), "Unstaged a version that differs from the folder, in"));
  }

  discard(paths: string[]): Promise<void> {
    return this.mutate(async () => {
      const here = repo.here();
      const { discarded, failed } = await api.discardPaths(paths);
      if (failed) toasts.error(failed);
      if (discarded) {
        const files = discarded.files === 1 ? "file" : "files";
        this.offerUndo(`Discarded ${discarded.files.toLocaleString("en")} ${files}.`, discarded.id, here);
      }
    });
  }

  /** Does it with single lines of the open diff. */
  changeLines(path: string, to: LinesTo, lines: DiffLine[]): Promise<void> {
    return this.mutate(async () => {
      const here = repo.here();
      const { discarded, failed } = await api.changeLines(path, to, $state.snapshot(lines));
      if (failed) toasts.error(failed);
      if (discarded) this.offerUndo(`Discarded ${lines.length} ${lines.length === 1 ? "line" : "lines"}.`, discarded.id, here);
    });
  }

  /** Ignores new files, and offers Undo. */
  ignore(paths: string[], target: IgnoreTarget, onlyHere: boolean): Promise<void> {
    return this.mutate(async () => {
      const here = repo.here();
      const { rules, added, created, shownBy } = await api.ignore(paths, target, onlyHere);
      if (!here.isOpen()) return;
      const undo = added === "" ? null : () => void this.mutate(() => api.undoIgnore(added, created, onlyHere));
      if (shownBy) {
        this.shownAgain = { by: shownBy, undo };
        return;
      }
      const what = rules.length === 1 ? rules[0] : `${rules.length} rules`;
      const message = onlyHere ? `Ignored ${what} only on this computer.` : `Added ${what} to .gitignore.`;
      if (undo) toasts.undo(message, undo);
      else toasts.info(`${what} was there already.`);
    });
  }

  /** Takes the new files of these folders out of the commit and ignores the folders. The files stay. */
  ignoreFolders(folders: string[]): Promise<void> {
    return this.mutate(async () => {
      const here = repo.here();
      const { rules, added, created } = await api.ignoreFolders(folders);
      if (!here.isOpen()) return;
      const what = rules.length === 1 ? rules[0] : `${rules.length} folders`;
      if (added === "") toasts.info(`${what} was there already.`);
      else toasts.undo(`Added ${what} to .gitignore.`, () => void this.mutate(() => api.undoIgnore(added, created, false)));
    });
  }

  /** An Undo belongs to its repository: after another one was opened it is only told. */
  private offerUndo(message: string, id: string, here = repo.here()): void {
    if (!here.isOpen()) toasts.info(here.say(message));
    else toasts.undo(message, () => void this.undoDiscard(id));
  }

  /** Brings the files back, but none that changed since. */
  private undoDiscard(id: string): Promise<void> {
    return this.mutate(async () => {
      let left: string[];
      try {
        left = await api.undoDiscard(id);
      } catch (e) {
        // A program may hold a file: what did not come back is still kept.
        if (api.toApiError(e).kind === "files_in_use") this.offerUndo("Some files are still discarded.", id);
        throw e;
      }
      if (left.length === 1) toasts.info("Left 1 file as it is: it changed after the discard.");
      else if (left.length > 1) toasts.info(`Left ${left.length} files as they are: they changed after the discard.`);
    });
  }

  /** What the file held is kept: Undo brings it back. */
  putOldVersion(path: string, id: string, then: string): Promise<void> {
    return this.mutate(async () => {
      const here = repo.here();
      const { discarded, failed } = await api.putOldVersion(path, id, then);
      if (failed) toasts.error(failed);
      else if (!discarded) toasts.info(here.say("The folder has this version already."));
      if (discarded) this.offerUndo("The old version is in the folder.", discarded.id, here);
    });
  }

  takeVersion(path: string, side: "mine" | "theirs"): Promise<void> {
    return this.mutate(async () => {
      const { failed } = await api.takeVersion(path, side);
      if (failed) throw failed;
      if (this.choosing === path) this.choosing = null;
    });
  }

  /** After a file was marked as resolved: its conflict can be opened again. */
  offerUnresolve(path: string): void {
    const here = repo.here();
    const now = this.view?.entries.find((e) => e.path === path);
    if (now?.conflicted || this.view?.merging?.what !== "merge") return;
    toasts.undoBriefly("Marked 1 file as resolved.", () => {
      if (here.isOpen()) void this.mutate(() => api.unresolve(path));
    });
  }

  abortMerge(): Promise<void> {
    this.choosing = null;
    return this.mutate(async () => {
      const here = repo.here();
      const { discarded, failed } = await api.abortMerge();
      if (failed) throw failed;
      if (!discarded) return;
      const files = discarded.files === 1 ? "1 file" : `${discarded.files.toLocaleString("en")} files`;
      toasts.success(here.say(`Merge aborted. Gate keeps what ${files} held for 14 days.`));
    });
  }

  /** Restores left-over files; the backend keeps any that changed since. */
  restoreLeftOver(paths: string[]): Promise<void> {
    return this.mutate(async () => {
      const kept = (await api.restoreLeftOver(paths)).length;
      if (kept > 0) toasts.info(`Kept ${kept} ${kept === 1 ? "file" : "files"} that changed since or ${kept === 1 ? "is" : "are"} staged.`);
    });
  }

  /**
   * Stages or unstages one row depending on its side. If it is the marked one,
   * the mark then goes to its neighbour, not with it to the other section.
   */
  async toggle(sel: Selection): Promise<void> {
    const leaving = { from: sel, paths: this[sel.side].map((e) => e.path) };
    this.leaving = leaving;
    await (sel.side === "staged" ? this.unstage([sel.path]) : this.stage([sel.path]));
    if (this.leaving === leaving) this.leaving = null;
  }

  /** Stages or unstages all the selected files, without `leftOut`. The mark goes on as in `toggle`. */
  async toggleSeveral(leftOut: (e: ChangeEntry) => boolean): Promise<void> {
    const from = this.selected;
    const entries = this.several.filter((e) => !leftOut(e));
    if (!from || entries.length === 0) return;
    const leaving = { from, paths: this[from.side].map((e) => e.path) };
    this.leaving = leaving;
    await (from.side === "staged" ? this.unstage(entries.map((e) => e.path)) : this.stageAll(entries));
    if (this.leaving === leaving) {
      this.leaving = null;
      // One that stayed behind is still selected, but by itself.
      if (this.selected && this.several.length > 0) this.select(this.selected);
    }
  }

  /** The row below the one that left, or the one above it, or the first of the other section. */
  private neighbour(): Selection | null {
    const { from, paths } = this.leaving!;
    const here = new Set(this.seen(from.side).map((e) => e.path));
    const at = paths.indexOf(from.path);
    const path = paths.slice(at + 1).find((p) => here.has(p)) ?? paths.slice(0, at).reverse().find((p) => here.has(p));
    return path === undefined ? (this.rows()[0] ?? null) : { path, side: from.side };
  }

  /**
   * Commits the index; true on success. When the commit would contain files
   * left over by a switch or pull, `confirm` is asked first.
   */
  async commit(message: string, confirm?: (files: AffectedFile[]) => Promise<boolean>): Promise<boolean> {
    if (this.committing) return false;
    const here = repo.here();
    const branch = repo.summary?.branch;
    const files = this.stagedTotal;
    const merge = this.view?.merging?.what === "merge";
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
      if (here.isOpen()) this.wholeEnough = [];
      const done = `Committed ${shortId(id)}`;
      if (merge && here.isOpen()) toasts.success("The merge is finished.");
      else if (branch && here.isOpen()) {
        this.last = { id, summary: message.split("\n")[0] };
        toasts.undoBriefly(
          `Committed ${files} ${files === 1 ? "file" : "files"} to ${branch}.`,
          () => void this.undoCommit(),
        );
      } else toasts.success(here.say(branch ? `${done} to ${branch}` : `${done}. It belongs to no branch yet.`));
      return true;
    } catch (e) {
      here.failed(e);
      return false;
    } finally {
      if (here.isOpen()) this.committing = false;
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
      here.failed(e);
    } finally {
      done();
      if (here.isOpen() && --this.pendingMutations === 0) this.busy = false;
    }
    await this.refresh();
  }

  /** Keeps the selection on the same file (following it across sections). */
  private reconcileSelection(): void {
    const sel = this.selected;
    if (sel) {
      if (this.entry(sel)) return;
      if (this.leaving && keyOf(this.leaving.from) === keyOf(sel)) {
        this.selected = this.neighbour();
        this.markOnly();
        this.diff = null;
        this.diffFull = false;
        this.diffLoading = this.selected !== null;
        return;
      }
      const other: Selection = { path: sel.path, side: sel.side === "staged" ? "unstaged" : "staged" };
      if (this.entry(other)) {
        this.selected = other;
        this.markOnly();
        return;
      }
    }
    // Nothing selected yet, or the file is gone: prefer the first change.
    const first = this.unstaged[0] ?? this.staged[0];
    this.selected = first
      ? { path: first.path, side: this.unstaged[0] ? "unstaged" : "staged" }
      : null;
    this.markOnly();
    this.diffFull = false;
  }

  private markOnly(): void {
    this.marked = this.selected ? [this.selected.path] : [];
    this.anchor = this.selected?.path ?? null;
  }
}

export const changes = new ChangesStore();
