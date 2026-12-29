import * as api from "../api";
import { exactTime, shortId } from "../format";
import type { Elsewhere } from "../types";
import { repo } from "./repo.svelte";

/** Protected files that somebody changed on another branch, as of the last fetch. A hint, not a lock. */
class ElsewhereStore {
  files = $state.raw<ReadonlyMap<string, Elsewhere>>(new Map());
  /** Files that are newer on the default branch and are about to be staged, for the dialog. */
  asked = $state.raw<Elsewhere[]>([]);

  private seq = 0;
  private answer: ((go: boolean) => void) | null = null;
  /** What the person staged anyway: they are not asked about the same change again. */
  private known = new Set<string>();

  constructor() {
    repo.onOpen(() => {
      this.seq++;
      this.files = new Map();
      this.known.clear();
      this.reply(false);
    });
  }

  async load(): Promise<void> {
    const mine = ++this.seq;
    try {
      const files = await api.changedElsewhere();
      if (mine === this.seq) this.files = new Map(files.map((f) => [f.path, f]));
    } catch {
      // Without a default branch, say, nothing is known: no hint is better than an old one.
      if (mine === this.seq) this.files = new Map();
    }
  }

  /** Whether `paths` may be staged: asks when one is newer on the default branch. */
  mayStage(paths: string[]): true | Promise<boolean> {
    const key = (f: Elsewhere) => `${f.commit}:${f.path}`;
    const newer = paths.map((p) => this.files.get(p)).filter((f) => f !== undefined && f.newer && !this.known.has(key(f))) as Elsewhere[];
    if (newer.length === 0) return true;
    this.reply(false);
    this.asked = newer;
    return new Promise((resolve) => {
      this.answer = (go) => {
        if (go) for (const f of newer) this.known.add(key(f));
        resolve(go);
      };
    });
  }

  reply(go: boolean): void {
    const answer = this.answer;
    this.answer = null;
    this.asked = [];
    answer?.(go);
  }
}

export const elsewhere = new ElsewhereStore();

export const elsewhereText = (f: Elsewhere) => (f.newer ? `Newer on ${f.branch}` : `Also on ${f.branch}`);
export const elsewhereHint = (f: Elsewhere) => `${f.author}, ${exactTime(f.time)}, ${shortId(f.commit)}`;
