import * as api from "../api";
import type { CopiedRules, RemovedRule, RepoFileId, Repair, RepoFileView } from "../types";
import { repo } from "./repo.svelte";

type Done =
  | { what: "created"; file: RepoFileView; text: string }
  /** Folders that got a `.gitkeep`. */
  | { what: "kept"; folders: string[] }
  | { what: "repaired"; file: RepoFileView; how: Repair }
  /** A line that left the `.gitignore`. */
  | { what: "removed"; line: number; removed: RemovedRule }
  /** Rules from another repository, in both files. */
  | { what: "copied"; count: number; copied: CopiedRules }
  /** Rules for LFS at the end of the `.gitattributes`. */
  | { what: "protected"; count: number; text: string; created: boolean }
  /** Rules at the end of the `.gitignore`. */
  | { what: "added"; count: number; text: string };

/** The last thing that Repository files wrote, for its Undo: it outlives the screen. */
class RepoFilesStore {
  done = $state.raw<Done | null>(null);

  /** The screen opens the dialog for this file as soon as it can. */
  wanted = $state<RepoFileId | null>(null);

  constructor() {
    repo.onOpen(() => (this.done = this.wanted = null));
  }

  /** Forgets it once it can't be taken back any more. */
  async check(): Promise<void> {
    const asked = this.done;
    // The files themselves say whether a repair still holds.
    if (!asked || asked.what === "repaired" || asked.what === "kept" || asked.what === "removed" || asked.what === "copied") return;
    const id = asked.what === "created" ? asked.file.id : asked.what === "protected" ? "gitattributes" : "gitignore";
    try {
      const can = await api.canUndoRepoFile(id, asked.text, asked.what !== "created");
      if (!can && this.done === asked) this.done = null;
    } catch {
      // Undo looks again by itself, and says why it can't.
    }
  }

  async undo(): Promise<void> {
    const asked = this.done;
    if (!asked) return;
    if (asked.what === "repaired") await api.undoRepairRepoFile(asked.file.id, $state.snapshot(asked.how));
    else if (asked.what === "kept") await api.undoKeepFolders(asked.folders);
    else if (asked.what === "created") await api.undoRepoFile(asked.file.id, asked.text);
    else if (asked.what === "copied") await api.undoCopyRules($state.snapshot(asked.copied));
    else if (asked.what === "removed") await api.undoRemoveRule($state.snapshot(asked.removed));
    else if (asked.what === "protected") await api.undoProtect({ added: asked.text, created: asked.created });
    else await api.undoAddRules(asked.text);
    if (this.done === asked) this.done = null;
  }
}

export const repoFiles = new RepoFilesStore();
