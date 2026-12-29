import * as api from "../api";
import { isRefused, toApiError } from "../api";
import type { MenuEntry } from "../menu";
import { route } from "../route.svelte";
import type { FoundCommit, HistoryRow } from "../types";
import { history } from "./history.svelte";
import { repo } from "./repo.svelte";

/** Commits of one file per request. */
export const FILE_PAGE = 100;
/** Enough to look through; a further word finds less. */
const MAX_FOUND = 1000;
/** Typing is over after this many milliseconds. */
const PAUSE = 250;

/** What History lists in place of all commits: a search, or one file. */
class FinderStore {
  text = $state("");
  /** The file whose commits are listed. */
  path = $state<string | null>(null);
  rows = $state.raw<FoundCommit[]>([]);
  /** Commits that the search has read. */
  looked = $state(0);
  running = $state(false);
  /** The person stopped it, or there are too many. */
  stopped = $state(false);
  error = $state<string | null>(null);
  hasMore = $state(false);
  index = $state(-1);

  private seq = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;

  active = $derived(this.path !== null || this.text.trim() !== "");

  constructor() {
    repo.onOpen(() => this.close());
  }

  /** Back to all commits. */
  close(): void {
    this.begin();
    this.text = "";
    this.path = null;
    history.pick(null);
  }

  search(text: string): void {
    this.begin();
    this.path = null;
    this.text = text;
    history.pick(null);
    if (!text.trim()) return;
    this.running = true;
    this.timer = setTimeout(() => void this.look(this.seq), PAUSE);
  }

  openFile(path: string): Promise<void> {
    this.begin();
    this.text = "";
    this.path = path;
    history.pick(null);
    return this.readFile(this.seq);
  }

  /** Finds one commit, on whatever branch, and shows it. */
  async openCommit(id: string): Promise<void> {
    this.begin();
    this.path = null;
    this.text = id;
    history.pick(null);
    this.running = true;
    const seq = this.seq;
    await this.look(seq);
    if (seq === this.seq) this.select(0);
  }

  /** The next page of the file's commits. */
  async more(): Promise<void> {
    if (this.path !== null && this.hasMore && !this.running) await this.readFile(this.seq);
  }

  again(): void {
    if (this.path !== null) void this.openFile(this.path);
    else this.search(this.text);
  }

  stop(): void {
    this.seq++;
    clearTimeout(this.timer);
    this.running = false;
    this.stopped = true;
  }

  select(index: number): void {
    const row = this.rows[index];
    if (!row) return;
    this.index = index;
    const found: HistoryRow = { ...row, refs: [], graph: { column: 0, parentColumns: [], width: 1 } };
    history.pick(found);
  }

  private begin(): void {
    this.seq++;
    clearTimeout(this.timer);
    this.rows = [];
    this.looked = 0;
    this.running = false;
    this.stopped = false;
    this.error = null;
    this.hasMore = false;
    this.index = -1;
  }

  private async look(seq: number): Promise<void> {
    try {
      for (;;) {
        const page = await api.searchHistory(this.text, this.looked);
        if (seq !== this.seq) return;
        this.rows = [...this.rows, ...page.commits];
        this.looked = page.looked;
        if (page.done) break;
        if (this.rows.length >= MAX_FOUND) {
          this.stopped = true;
          break;
        }
      }
    } catch (e) {
      if (seq === this.seq && !isRefused(e)) this.error = toApiError(e).message;
    } finally {
      if (seq === this.seq) this.running = false;
    }
  }

  private async readFile(seq: number): Promise<void> {
    const path = this.path;
    if (path === null) return;
    this.running = true;
    try {
      const page = await api.fileHistory(path, this.rows.length, FILE_PAGE);
      if (seq !== this.seq) return;
      this.rows = [...this.rows, ...page];
      this.hasMore = page.length === FILE_PAGE;
    } catch (e) {
      if (seq !== this.seq || isRefused(e)) return;
      this.hasMore = false;
      this.error = toApiError(e).message;
    } finally {
      if (seq === this.seq) this.running = false;
    }
  }
}

export const finder = new FinderStore();

export const historyItem = (path: string): MenuEntry => ({
  label: "File history",
  run: () => {
    void finder.openFile(path);
    route.go("history");
  },
});
