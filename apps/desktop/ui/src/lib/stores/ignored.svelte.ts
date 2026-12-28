import * as api from "../api";
import type { IgnoredFiles, IgnoredRow } from "../types";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

/** The files that rules hide. They are only looked for while a person wants to see them. */
class IgnoredStore {
  shown = $state(false);
  view = $state.raw<IgnoredFiles | null>(null);
  /** The row whose rule is explained. */
  asked = $state.raw<IgnoredRow | null>(null);
  #asked = 0;

  constructor() {
    repo.onOpen(() => {
      this.hide();
      this.view = null;
    });
  }

  show(): void {
    this.shown = true;
    void this.load();
  }

  hide(): void {
    this.shown = false;
    this.asked = null;
    this.#asked++;
  }

  async load(): Promise<void> {
    const mine = ++this.#asked;
    try {
      const next = await api.ignoredFiles();
      if (mine === this.#asked) this.view = next;
    } catch (e) {
      if (mine !== this.#asked || api.isRefused(e)) return;
      toasts.error(e, { background: this.view !== null });
      if (!this.view) this.shown = false;
    }
  }

  rows(filter: string): IgnoredRow[] {
    const wanted = filter.trim().toLowerCase();
    return (this.view?.rows ?? []).filter((r) => r.path.toLowerCase().includes(wanted));
  }
}

export const ignored = new IgnoredStore();
