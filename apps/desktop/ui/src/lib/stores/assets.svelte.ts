import * as api from "../api";
import { isOver, isRefused, toApiError } from "../api";
import type { ApiErrorData, AssetFacets, AssetKind, AssetQuery, AssetRow, AssetSort, AssetsSummary, LockFilter } from "../types";
import { repo } from "./repo.svelte";

/** Rows per request (the backend allows 500). */
export const ASSET_PAGE = 200;
/** Pages kept around the visible rows; the rest of the list stays in Rust. */
const PAGES_KEPT = 8;
const SEARCH_DEBOUNCE_MS = import.meta.env.MODE === "test" ? 0 : 120;

export interface AssetFilters {
  search: string;
  kind: AssetKind | null;
  folder: string;
  changed: boolean;
  /** Mock-only until Barrage Keeper is linked. */
  lock: LockFilter;
}

const NO_FILTERS: AssetFilters = { search: "", kind: null, folder: "", changed: false, lock: "all" };

interface Head {
  revision: number;
  /** The folder `facets.folders` are in; `filters.folder` may already be the next one. */
  folder: string;
  totalRows: number;
  matches: number;
  facets: AssetFacets | null;
}

/**
 * The protected files of the open repository. The list itself stays in the
 * backend: this holds the filters and the pages around the visible rows.
 */
class AssetsStore {
  /** Null until the list was read, and again after a read failed. */
  summary = $state.raw<AssetsSummary | null>(null);
  /** Why there is no list. */
  error = $state.raw<ApiErrorData | null>(null);
  loading = $state(false);
  /** Why rows of an existing list could not be read. */
  pageError = $state<string | null>(null);
  filters = $state.raw<AssetFilters>(NO_FILTERS);
  expanded = $state.raw<readonly string[]>([]);
  head = $state.raw<Head | null>(null);

  private pages = $state.raw<ReadonlyMap<number, AssetRow[]>>(new Map());

  /** All rows by position; `undefined` where the page is not here yet. */
  readonly rows = $derived.by(() => {
    const pages = this.pages;
    const length = this.head?.totalRows ?? 0;
    return {
      length,
      slice: (start: number, end: number) => {
        const out: (AssetRow | undefined)[] = [];
        for (let i = start; i < Math.min(end, length); i++) {
          out.push(pages.get(Math.floor(i / ASSET_PAGE))?.[i % ASSET_PAGE]);
        }
        return out;
      },
    };
  });

  readonly filtered = $derived(
    this.filters.search.trim() !== "" ||
      this.filters.kind !== null ||
      this.filters.folder !== "" ||
      this.filters.changed ||
      this.filters.lock !== "all",
  );

  /** Bumped when another repository opens: answers for the old one are dropped. */
  private epoch = 0;
  private running: Promise<void> | null = null;
  private again = false;
  /** Bumped when the wanted rows change: answers for older filters are dropped. */
  private querySeq = 0;
  private requested = new Set<number>();
  private visible = { first: 0, last: 1 };
  private debounce: ReturnType<typeof setTimeout> | null = null;

  constructor() {
    repo.onOpen(() => this.reset());
  }

  reset(): void {
    this.epoch++;
    this.running = null;
    this.again = false;
    this.loading = false;
    this.filters = NO_FILTERS;
    this.expanded = [];
    this.sort = "path";
    this.descending = false;
    this.error = null;
    this.dropList();
  }

  private dropList(): void {
    this.querySeq++;
    if (this.debounce) clearTimeout(this.debounce);
    this.debounce = null;
    this.requested.clear();
    this.visible = { first: 0, last: 1 };
    this.summary = null;
    this.head = null;
    this.pages = new Map();
    this.pageError = null;
  }

  /**
   * Brings the list up to date. One request at a time: calls made while one
   * runs share a single follow-up, so watcher events never pile up behind a
   * slow first listing.
   */
  load(): Promise<void> {
    if (!repo.summary) return Promise.resolve();
    if (this.running) {
      this.again = true;
      return this.running;
    }
    const epoch = this.epoch;
    const run = async () => {
      this.loading = true;
      do {
        this.again = false;
        await this.loadOnce(epoch);
      } while (this.again && epoch === this.epoch);
      if (epoch !== this.epoch) return;
      this.loading = false;
      this.running = null;
    };
    this.running = run();
    return this.running;
  }

  private async loadOnce(epoch: number): Promise<void> {
    try {
      const summary = await api.loadAssets();
      if (epoch !== this.epoch) return;
      this.summary = summary;
      this.error = null;
      if (summary.revision !== this.head?.revision) await this.restart();
    } catch (e) {
      if (epoch !== this.epoch || isOver(e)) return;
      // Fail closed: an old list could name files whose protection changed.
      this.dropList();
      const { kind, message } = toApiError(e);
      this.error = { kind, message };
    }
  }

  /** Changes filters and shows the result from its top. */
  filter(change: Partial<AssetFilters>): void {
    this.filters = { ...this.filters, ...change };
    this.visible = { first: 0, last: Math.max(1, this.visible.last - this.visible.first) };
    if (this.debounce) clearTimeout(this.debounce);
    this.debounce = null;
    if (!("search" in change)) {
      void this.restart();
      return;
    }
    this.debounce = setTimeout(() => {
      this.debounce = null;
      void this.restart();
    }, SEARCH_DEBOUNCE_MS);
  }

  clearFilters(): void {
    this.filter({ ...NO_FILTERS });
  }

  sort = $state<AssetSort>("path");
  descending = $state(false);

  /** Sorts by a column, then the other way round, then folder by folder again. */
  sortBy(column: AssetSort): void {
    if (this.sort !== column) [this.sort, this.descending] = [column, false];
    else if (!this.descending) this.descending = true;
    else [this.sort, this.descending] = ["path", false];
    void this.restart();
  }

  /** Lists the actors of `level` one by one, or folds them again ("" = level not known). */
  toggle(level: string): void {
    this.expanded = this.expanded.includes(level)
      ? this.expanded.filter((l) => l !== level)
      : [...this.expanded, level];
    void this.restart();
  }

  /** Tells which rows [first, last) are on screen; reads the ones that are missing. */
  show(first: number, last: number): void {
    this.visible = { first, last: Math.max(last, first + 1) };
    if (this.head) this.fetchMissing();
  }

  /** Reads the visible rows again after they failed. */
  retry(): void {
    void this.restart();
  }

  private query(): AssetQuery {
    const { lock, ...query } = this.filters;
    return { ...query, expanded: [...this.expanded], sort: this.sort, descending: this.descending, ...(lock === "all" ? {} : { lock }) };
  }

  private visiblePages(): number[] {
    const from = Math.floor(this.visible.first / ASSET_PAGE);
    const to = Math.floor((this.visible.last - 1) / ASSET_PAGE);
    return Array.from({ length: to - from + 1 }, (_, i) => from + i);
  }

  /** Reads the visible rows for the current filters; the old ones stay until then. */
  private async restart(): Promise<void> {
    if (!this.summary) return;
    const seq = ++this.querySeq;
    const wanted = this.visiblePages();
    this.requested = new Set(wanted);
    const query = this.query();
    try {
      const got = await Promise.all(
        wanted.map((page, i) => api.assetsPage(query, page * ASSET_PAGE, ASSET_PAGE, i === 0)),
      );
      if (seq !== this.querySeq) return;
      const { revision, totalRows, matches, facets } = got[0];
      // The list moved on between two answers.
      if (got.some((p) => p.revision !== revision)) return await this.restart();
      this.pages = new Map(wanted.map((page, i) => [page, got[i].rows]));
      this.head = { revision, folder: query.folder, totalRows, matches, facets };
      this.pageError = null;
      this.fetchMissing();
    } catch (e) {
      if (seq === this.querySeq) this.failed(e);
    }
  }

  private fetchMissing(): void {
    const total = this.head?.totalRows ?? 0;
    for (const page of this.visiblePages()) {
      if (page * ASSET_PAGE < total && !this.requested.has(page)) void this.fetchPage(page);
    }
  }

  private async fetchPage(page: number): Promise<void> {
    const seq = this.querySeq;
    this.requested.add(page);
    try {
      const got = await api.assetsPage(this.query(), page * ASSET_PAGE, ASSET_PAGE, false);
      if (seq !== this.querySeq) return;
      if (got.revision !== this.head?.revision) return await this.restart();
      const pages = new Map(this.pages).set(page, got.rows);
      const middle = (this.visible.first + this.visible.last) / 2 / ASSET_PAGE - 0.5;
      const far = [...pages.keys()].sort((a, b) => Math.abs(a - middle) - Math.abs(b - middle)).slice(PAGES_KEPT);
      for (const p of far) {
        pages.delete(p);
        this.requested.delete(p);
      }
      this.pages = pages;
      this.pageError = null;
    } catch (e) {
      if (seq !== this.querySeq) return;
      this.requested.delete(page);
      this.failed(e);
    }
  }

  private failed(e: unknown): void {
    if (isRefused(e)) return;
    const err = toApiError(e);
    // The backend dropped its list: read it again, which also tells why.
    if (err.kind === "assets_not_loaded") void this.load();
    // An inner failure ("task 214 panicked") tells the person nothing.
    else this.pageError = err.kind === "internal" ? "Barrage Gate ran into an error of its own" : err.message;
  }
}

export const assets = new AssetsStore();
