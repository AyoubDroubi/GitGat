import * as api from "../api";
import { isRefused, toApiError } from "../api";
import type { LockRules } from "../types";
import { repo } from "./repo.svelte";

/** Lockable rules of the open repository's default branch (Assets screen). */
class LocksStore {
  rules = $state.raw<LockRules | null>(null);
  error = $state<string | null>(null);
  loading = $state(false);

  private seq = 0;
  private loadedFor: string | null = null;

  constructor() {
    repo.onOpen(() => this.reset());
  }

  reset(): void {
    this.seq++;
    this.rules = null;
    this.error = null;
    this.loading = false;
    this.loadedFor = null;
  }

  /** Reads the rules once per default-branch tree of the open repository. */
  async load(tree: string): Promise<void> {
    if (!repo.summary || this.loadedFor === tree) return;
    this.loadedFor = tree;
    const seq = ++this.seq;
    this.loading = true;
    try {
      const rules = await api.lockRules();
      if (seq !== this.seq) return;
      this.rules = rules;
      this.error = null;
    } catch (e) {
      if (seq !== this.seq || isRefused(e)) return;
      this.rules = null;
      this.loadedFor = null;
      this.error = toApiError(e).message;
    } finally {
      if (seq === this.seq) this.loading = false;
    }
  }
}

export const locks = new LocksStore();
