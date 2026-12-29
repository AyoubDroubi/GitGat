import * as api from "../api";
import { isRefused, toApiError } from "../api";
import { friendlyMessage } from "../messages";
import type { Tag } from "../types";
import { history } from "./history.svelte";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

class TagsStore {
  list = $state.raw<Tag[]>([]);
  /** The section in Branches is unfolded. */
  open = $state(false);
  /** A tag is made, sent or deleted. */
  busy = $state(false);

  private seq = 0;

  constructor() {
    repo.onOpen(() => this.reset());
  }

  reset(): void {
    this.seq++;
    this.list = [];
    this.open = false;
    this.busy = false;
  }

  async refresh(): Promise<void> {
    if (!repo.summary) return;
    const seq = ++this.seq;
    try {
      const list = await api.listTags();
      if (seq === this.seq) this.list = list;
    } catch (e) {
      if (seq === this.seq && !isRefused(e)) toasts.error(e, { background: true });
    }
  }

  /** Resolves with why it did not work, for the dialog; null when it did. */
  async create(name: string, commit: string, message: string): Promise<string | null> {
    const here = repo.here();
    try {
      await this.work(() => api.createTag(name, commit, message));
      toasts.success(here.say(`Made the tag ${name}. It is only on this computer.`));
      return null;
    } catch (e) {
      return here.say(friendlyMessage(toApiError(e)));
    }
  }

  async push(name: string): Promise<void> {
    await this.tell(() => api.pushTag(name), `Pushed the tag ${name}`);
  }

  async remove(name: string): Promise<void> {
    await this.tell(() => api.deleteTag(name), `Deleted the tag ${name}`);
  }

  private async tell(run: () => Promise<unknown>, done: string): Promise<void> {
    if (this.busy) return;
    const here = repo.here();
    try {
      await this.work(run);
      toasts.success(here.say(done));
    } catch (e) {
      here.failed(e);
    }
  }

  private async work(run: () => Promise<unknown>): Promise<void> {
    const here = repo.here();
    this.busy = true;
    try {
      await run();
    } finally {
      if (here.isOpen()) {
        this.busy = false;
        void this.refresh();
        void history.refresh();
      }
    }
  }
}

export const tags = new TagsStore();
