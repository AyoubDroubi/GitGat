import * as api from "../api";
import { toApiError } from "../api";
import type { LockRules } from "../types";
import { repo } from "./repo.svelte";

/** Lockable rules of the open repository's default branch (Locks screen). */
class LocksStore {
  rules = $state.raw<LockRules | null>(null);
  error = $state<string | null>(null);
  loading = $state(false);
  /** Unix ms of the last successful read. */
  updatedAt = $state<number | null>(null);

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
    this.updatedAt = null;
    this.loadedFor = null;
  }

  /** Reads the rules once per open repository (`force` re-reads them). */
  async load(force = false): Promise<void> {
    const root = repo.summary?.root ?? null;
    if (!root) return;
    if (!force && this.loadedFor === root) return;
    this.loadedFor = root;
    const seq = ++this.seq;
    this.loading = true;
    try {
      const rules = await api.lockRules();
      if (seq !== this.seq) return;
      this.rules = rules;
      this.error = null;
      this.updatedAt = Date.now();
    } catch (e) {
      if (seq !== this.seq) return;
      this.rules = null;
      this.error = toApiError(e).message;
    } finally {
      if (seq === this.seq) this.loading = false;
    }
  }
}

export const locks = new LocksStore();
