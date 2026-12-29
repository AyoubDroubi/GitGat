import { view } from "../view.svelte";
import * as api from "../api";
import { isRefused, toApiError } from "../api";
import { GraphLayout } from "../graph";
import type { CommitFiles, FileDiff, HistoryRow } from "../types";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

/** Rows per `history_page` request. */
export const HISTORY_PAGE = 100;
/** Largest page the backend serves (`history::MAX_PAGE`). */
const MAX_PAGE = 1000;
/** How many more commits `find` reads before it gives up. */
const FIND_LIMIT = 2000;
/** The next page loads when the end is within this many viewports. */
const PREFETCH_VIEWPORTS = 2;

/**
 * Loaded pages of the all-branches history, its graph, the selection and the
 * selected commit's files and file diff.
 */
class HistoryStore {
  /** Replaced (never mutated) on every page so the list and canvas redraw. */
  rows = $state.raw<HistoryRow[]>([]);
  hasMore = $state(false);
  /** A page request is in flight. */
  loading = $state(false);
  /** The first page failed: shown in place with Try again. */
  error = $state<string | null>(null);
  /** At least one page arrived for the open repository. */
  loaded = $state(false);
  selectedIndex = $state(-1);
  /** A commit that another screen wants to be shown: History goes to it. */
  wanted = $state<string | null>(null);
  /** Edges of `rows`; rebuilt with each page (see `GraphLayout`). */
  edges = $state.raw<GraphLayout["edges"]>([]);

  /** Files of the selected commit. */
  files = $state.raw<CommitFiles | null>(null);
  filesLoading = $state(false);
  filesError = $state<string | null>(null);
  /** Message of the selected commit after its first line; empty while it is read. */
  description = $state("");
  descriptionFailed = $state(false);
  /** Path of the file whose diff is open. */
  selectedFile = $state<string | null>(null);
  fileDiff = $state.raw<FileDiff | null>(null);
  fileDiffLoading = $state(false);
  fileDiffFull = $state(false);
  fileDiffFailed = $state(false);

  /** Id of the commit that `find` looks for. */
  looking = $state<string | null>(null);

  /** Scroll offset of the list, restored when the screen is shown again. */
  scrollTop = 0;

  readonly layout = new GraphLayout();
  private seq = 0;
  private inflight: Promise<void> | null = null;
  private filesFor: string | null = null;
  /** `tipsSignature` of the loaded rows. */
  private signature: string | null = null;
  private filesSeq = 0;
  private filesPromise: Promise<void> = Promise.resolve();
  private diffSeq = 0;

  /** A commit of a search, shown in place of the selected one. */
  private picked = $state.raw<HistoryRow | null>(null);
  selected = $derived(this.picked ?? (this.selectedIndex >= 0 ? (this.rows[this.selectedIndex] ?? null) : null));
  /** Widest lane count among the loaded rows. */
  lanes = $derived(this.rows.reduce((m, r) => Math.max(m, r.graph.width, r.graph.column + 1), 1));

  constructor() {
    repo.onOpen(() => this.reset());
  }

  reset(): void {
    this.seq++;
    this.inflight = null;
    this.signature = null;
    this.rows = [];
    this.edges = [];
    this.layout.reset();
    this.hasMore = false;
    this.loading = false;
    this.loaded = false;
    this.error = null;
    this.selectedIndex = -1;
    this.wanted = null;
    this.picked = null;
    this.looking = null;
    this.scrollTop = 0;
    this.clearFiles();
  }

  /** First page, unless one is loaded already. */
  load(): Promise<void> {
    if (this.loaded || this.inflight) return this.inflight ?? Promise.resolve();
    return this.track(this.fetchRows(0, HISTORY_PAGE, false));
  }

  /** The next page, when there is one and none is loading. */
  loadMore(): Promise<void> {
    if (this.inflight) return this.inflight;
    if (!this.loaded || !this.hasMore) return Promise.resolve();
    return this.track(this.fetchRows(this.rows.length, HISTORY_PAGE, true));
  }

  /**
   * Reloads from the top after a commit, sync or branch change: as many rows
   * as are loaded (at least a page), so the list keeps its length and scroll
   * position, and the selection follows its commit id.
   */
  async refresh(): Promise<void> {
    if (!repo.summary) return;
    if (!this.loaded) {
      this.seq++;
      this.inflight = null;
      return this.load();
    }
    this.seq++;
    this.inflight = null;
    return this.track(this.fetchRows(0, Math.max(HISTORY_PAGE, this.rows.length), false));
  }

  /**
   * After `repo-changed`: asks for one row and reloads from the top only
   * when the tips signature moved (a commit or switch made outside the app).
   * Cheap: served from the backend's walk cache when nothing moved.
   */
  async revalidate(): Promise<void> {
    if (!repo.summary || !this.loaded || this.inflight) return;
    const seq = this.seq;
    try {
      const page = await api.historyPage(0, 1);
      if (seq !== this.seq || this.inflight) return;
      if (page.tipsSignature !== this.signature) await this.refresh();
    } catch {
      // Decoration only: the next page load or refresh reports real problems.
    }
  }

  /** Visible rows changed: prefetch when the end is near. */
  onRange(first: number, last: number): Promise<void> {
    const viewport = Math.max(1, last - first);
    if (this.rows.length - last <= PREFETCH_VIEWPORTS * viewport) return this.loadMore();
    return Promise.resolve();
  }

  select(index: number): void {
    if (index < 0 || index >= this.rows.length) return;
    this.looking = null;
    this.selectedIndex = index;
    this.syncFiles();
  }

  /** Shows a commit that need not be among `rows`; null goes back to the selected one. */
  pick(row: HistoryRow | null): void {
    if (this.picked === row) return;
    this.looking = null;
    this.picked = row;
    this.syncFiles();
  }

  /** Moves the selection by `delta`; returns the new index. */
  move(delta: number): number {
    if (this.rows.length === 0) return -1;
    this.looking = null;
    const from = this.selectedIndex < 0 ? 0 : this.selectedIndex + delta;
    this.selectedIndex = Math.max(0, Math.min(this.rows.length - 1, from));
    this.syncFiles();
    if (this.rows.length - this.selectedIndex < HISTORY_PAGE / 2) void this.loadMore();
    return this.selectedIndex;
  }

  /** Index of a loaded commit by id, or -1. */
  indexOf(id: string): number {
    return this.rows.findIndex((r) => r.id === id);
  }

  /**
   * Loads pages until the commit `id` is among them. "stopped" when the user
   * cancelled, chose another commit or opened another repository meanwhile.
   */
  async find(id: string, limit = FIND_LIMIT): Promise<"found" | "missing" | "stopped"> {
    const end = this.rows.length + limit;
    this.looking = id;
    // A list that is being read again brings no further rows.
    await this.inflight;
    if (this.looking !== id) return "stopped";
    while (this.indexOf(id) < 0 && this.hasMore && this.rows.length < end) {
      const before = this.rows.length;
      await this.loadMore();
      if (this.looking !== id) return "stopped";
      // The page failed; its error is shown already.
      if (this.rows.length === before) {
        this.looking = null;
        return "stopped";
      }
    }
    this.looking = null;
    return this.indexOf(id) < 0 ? "missing" : "found";
  }

  stopLooking(): void {
    this.looking = null;
  }

  /** Resolves when the selected commit's file list has loaded (tests). */
  filesReady(): Promise<void> {
    return this.filesPromise;
  }

  /** Opens the diff of `path` in the selected commit. */
  selectFile(path: string): Promise<void> {
    this.selectedFile = path;
    this.fileDiff = null;
    return this.loadFileDiff(false);
  }

  closeFile(): void {
    this.diffSeq++;
    this.selectedFile = null;
    this.fileDiff = null;
    this.fileDiffLoading = false;
    this.fileDiffFull = false;
  }

  showFullFileDiff(): Promise<void> {
    return this.loadFileDiff(true);
  }

  private track(run: Promise<void>): Promise<void> {
    const seq = this.seq;
    this.loading = true;
    const tracked = run.finally(() => {
      if (seq === this.seq) {
        this.loading = false;
        this.inflight = null;
      }
    });
    this.inflight = tracked;
    return tracked;
  }

  /**
   * Fetches `count` rows from `skip` (in pages of at most 1,000) and either
   * appends them or replaces the list. Results of an outdated request (repo
   * switch, newer refresh) are dropped.
   */
  private async fetchRows(skip: number, count: number, append: boolean): Promise<void> {
    if (!repo.summary) return;
    const seq = this.seq;
    try {
      let got: HistoryRow[] = [];
      let hasMore = true;
      let signature: string | null = null;
      let restarts = 0;
      while (got.length < count && hasMore) {
        const page = await api.historyPage(skip + got.length, Math.min(count - got.length, MAX_PAGE));
        if (seq !== this.seq) return;
        const expected = signature ?? (append ? this.signature : null);
        const moved = expected !== null && page.tipsSignature !== expected && (append || skip + got.length > 0);
        if (moved && restarts < 2) {
          restarts++;
          // The tips moved since the loaded rows (a commit, fetch or switch,
          // maybe outside the app): offsets are stale, so reload from the top
          // as many rows as were wanted in total.
          count = (append ? this.rows.length : 0) + count;
          append = false;
          skip = 0;
          got = [];
          hasMore = true;
          signature = null;
          continue;
        }
        signature = page.tipsSignature;
        got.push(...page.rows);
        hasMore = page.hasMore;
        if (page.rows.length === 0) break;
      }
      if (signature !== null) this.signature = signature;
      // Read after the awaits: a commit selected while the pages loaded wins.
      const keep = this.selected?.id ?? null;
      if (!append) this.layout.reset();
      this.layout.append(got);
      this.rows = append ? [...this.rows, ...got] : got;
      this.edges = [...this.layout.edges];
      this.hasMore = hasMore;
      this.loaded = true;
      this.error = null;
      if (!append) {
        this.selectedIndex = keep ? this.indexOf(keep) : -1;
        this.syncFiles();
      }
    } catch (e) {
      if (seq !== this.seq || isRefused(e)) return;
      if (!this.loaded) this.error = toApiError(e).message;
      // A reload from the top follows a commit, sync or outside change; a page
      // the user scrolled to is their action.
      else toasts.error(e, { background: !append });
    }
  }

  private clearFiles(): void {
    this.filesSeq++;
    this.filesFor = null;
    this.files = null;
    this.filesLoading = false;
    this.filesError = null;
    this.description = "";
    this.descriptionFailed = false;
    this.closeFile();
  }

  /** Loads the files of the selected commit when the selection moved to another commit. */
  private syncFiles(): void {
    const id = this.selected?.id ?? null;
    if (id === this.filesFor) return;
    this.clearFiles();
    if (!id) return;
    this.filesFor = id;
    const seq = this.filesSeq;
    this.filesLoading = true;
    void this.loadDescription(id, seq);
    this.filesPromise = (async () => {
      try {
        const files = await api.commitFiles(id);
        if (seq !== this.filesSeq) return;
        this.files = files;
      } catch (e) {
        if (seq !== this.filesSeq || isRefused(e)) return;
        this.filesError = toApiError(e).message;
      } finally {
        if (seq === this.filesSeq) this.filesLoading = false;
      }
    })();
  }

  private async loadDescription(id: string, seq: number): Promise<void> {
    try {
      const text = await api.commitDescription(id);
      if (seq === this.filesSeq) this.description = text;
    } catch (e) {
      if (seq === this.filesSeq && !isRefused(e)) this.descriptionFailed = true;
    }
  }

  reloadFileDiff(): Promise<void> {
    return this.loadFileDiff(this.fileDiffFull);
  }

  private async loadFileDiff(full: boolean): Promise<void> {
    const id = this.filesFor;
    const path = this.selectedFile;
    if (!id || !path) return;
    const seq = ++this.diffSeq;
    this.fileDiffLoading = true;
    this.fileDiffFailed = false;
    try {
      const diff = await api.commitFileDiff(id, path, full, view.ignoreSpaces);
      if (seq !== this.diffSeq) return;
      this.fileDiff = diff;
      this.fileDiffFull = full;
    } catch (e) {
      if (seq !== this.diffSeq || isRefused(e)) return;
      this.fileDiff = null;
      this.fileDiffFailed = true;
      toasts.error(e);
    } finally {
      if (seq === this.diffSeq) this.fileDiffLoading = false;
    }
  }
}

export const history = new HistoryStore();
