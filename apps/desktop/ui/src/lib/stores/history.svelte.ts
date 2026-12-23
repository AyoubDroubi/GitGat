import * as api from "../api";
import { GraphLayout } from "../graph";
import type { HistoryRow } from "../types";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

/** Rows per `history_page` request. */
export const HISTORY_PAGE = 100;
/** The next page loads when the end is within this many viewports. */
const PREFETCH_VIEWPORTS = 2;

/** Loaded pages of the all-branches history, its graph and the selection. */
class HistoryStore {
  /** Replaced (never mutated) on every page so the list and canvas redraw. */
  rows = $state.raw<HistoryRow[]>([]);
  hasMore = $state(false);
  /** A page request is in flight. */
  loading = $state(false);
  /** The first page failed: shown in place with Retry. */
  error = $state<string | null>(null);
  /** At least one page arrived for the open repository. */
  loaded = $state(false);
  selectedIndex = $state(-1);
  /** Edges of `rows`; rebuilt with each page (see `GraphLayout`). */
  edges = $state.raw<GraphLayout["edges"]>([]);

  readonly layout = new GraphLayout();
  private seq = 0;
  private inflight: Promise<void> | null = null;

  selected = $derived(this.selectedIndex >= 0 ? (this.rows[this.selectedIndex] ?? null) : null);
  /** Widest lane count among the loaded rows. */
  lanes = $derived(this.rows.reduce((m, r) => Math.max(m, r.graph.width, r.graph.column + 1), 1));

  constructor() {
    repo.onOpen(() => this.reset());
  }

  reset(): void {
    this.seq++;
    this.inflight = null;
    this.rows = [];
    this.edges = [];
    this.layout.reset();
    this.hasMore = false;
    this.loading = false;
    this.loaded = false;
    this.error = null;
    this.selectedIndex = -1;
  }

  /** First page, unless one is loaded already. */
  load(): Promise<void> {
    if (this.loaded || this.inflight) return this.inflight ?? Promise.resolve();
    return this.fetchPage(0, false);
  }

  /** The next page, when there is one and none is loading. */
  loadMore(): Promise<void> {
    if (this.inflight) return this.inflight;
    if (!this.loaded || !this.hasMore) return Promise.resolve();
    return this.fetchPage(this.rows.length, true);
  }

  /**
   * Reloads from the top (after a commit, sync or branch change), keeping
   * the selected commit when it is still in the first page.
   */
  async refresh(): Promise<void> {
    if (!repo.summary) return;
    const keep = this.selected?.id ?? null;
    this.seq++;
    this.inflight = null;
    await this.fetchPage(0, false);
    if (keep) {
      const at = this.rows.findIndex((r) => r.id === keep);
      this.selectedIndex = at;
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
    this.selectedIndex = index;
  }

  /** Moves the selection by `delta`; returns the new index. */
  move(delta: number): number {
    if (this.rows.length === 0) return -1;
    const from = this.selectedIndex < 0 ? 0 : this.selectedIndex + delta;
    this.selectedIndex = Math.max(0, Math.min(this.rows.length - 1, from));
    if (this.rows.length - this.selectedIndex < HISTORY_PAGE / 2) void this.loadMore();
    return this.selectedIndex;
  }

  /** Index of a loaded commit by id, or -1. */
  indexOf(id: string): number {
    return this.rows.findIndex((r) => r.id === id);
  }

  private fetchPage(skip: number, append: boolean): Promise<void> {
    if (!repo.summary) return Promise.resolve();
    const seq = this.seq;
    this.loading = true;
    const run = (async () => {
      try {
        const page = await api.historyPage(skip, HISTORY_PAGE);
        if (seq !== this.seq) return;
        if (!append) this.layout.reset();
        this.layout.append(page.rows);
        this.rows = append ? [...this.rows, ...page.rows] : page.rows;
        this.edges = [...this.layout.edges];
        this.hasMore = page.hasMore;
        this.loaded = true;
        this.error = null;
      } catch (e) {
        if (seq !== this.seq) return;
        if (!this.loaded) this.error = (e as { message?: string }).message ?? String(e);
        else toasts.error(e);
      } finally {
        if (seq === this.seq) {
          this.loading = false;
          this.inflight = null;
        }
      }
    })();
    this.inflight = run;
    return run;
  }
}

export const history = new HistoryStore();
