import * as api from "../api";
import type { RepoFileView } from "../types";
import { repo } from "./repo.svelte";

type Done =
  | { what: "created"; file: RepoFileView; text: string }
  /** Rules at the end of the `.gitignore`. */
  | { what: "added"; count: number; text: string };

/** The last thing that Repository files wrote, for its Undo: it outlives the screen. */
class RepoFilesStore {
  done = $state.raw<Done | null>(null);

  constructor() {
    repo.onOpen(() => (this.done = null));
  }

  /** Forgets it once it can't be taken back any more. */
  async check(): Promise<void> {
    const asked = this.done;
    if (!asked) return;
    const id = asked.what === "created" ? asked.file.id : "gitignore";
    try {
      const can = await api.canUndoRepoFile(id, asked.text, asked.what === "added");
      if (!can && this.done === asked) this.done = null;
    } catch {
      // Undo looks again by itself, and says why it can't.
    }
  }

  async undo(): Promise<void> {
    const asked = this.done;
    if (!asked) return;
    if (asked.what === "created") await api.undoRepoFile(asked.file.id, asked.text);
    else await api.undoAddRules(asked.text);
    if (this.done === asked) this.done = null;
  }
}

export const repoFiles = new RepoFilesStore();
