import * as api from "../api";
import type { CommitHelp } from "../types";
import { repo } from "./repo.svelte";

/** Who commits, the last messages and the template of the open repository. */
class CommitHelpStore {
  value = $state<CommitHelp | null>(null);
  saving = $state(false);
  private asked = 0;

  /** Nothing is shown until it is there, and nothing when it fails: a commit works without it. */
  async load(): Promise<void> {
    const asked = ++this.asked;
    const here = repo.here();
    let value: CommitHelp | null = null;
    try {
      value = await api.commitHelp();
    } catch {
      // As said above.
    }
    if (asked === this.asked && here.isOpen()) this.value = value;
  }

  reset(): void {
    this.asked++;
    this.value = null;
  }

  async saveIdentity(name: string, email: string): Promise<boolean> {
    if (this.saving) return false;
    const here = repo.here();
    this.saving = true;
    try {
      await api.setIdentity(name, email);
      if (here.isOpen()) await this.load();
      return true;
    } catch (e) {
      here.failed(e);
      return false;
    } finally {
      this.saving = false;
    }
  }
}

export const commitHelp = new CommitHelpStore();
