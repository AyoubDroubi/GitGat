import * as api from "../api";

/** So long after the last key the message is written down. */
export const SAVE_DRAFT_MS = 500;

/** A commit message that is being written. */
export class Draft {
  summary = $state("");
  description = $state("");
  private touched = false;
  private timer: ReturnType<typeof setTimeout> | null = null;
  /** One after the other: an older text must not arrive last. */
  private saving: Promise<unknown> = Promise.resolve();

  /** Without `root` it is kept in memory only. */
  constructor(private readonly root: string | null = null) {
    if (root !== null) void this.load(root);
  }

  /** The person typed: keep the text over a restart too. */
  typed(): void {
    this.touched = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => this.save(), SAVE_DRAFT_MS);
  }

  /** Writes down what is waiting, now. */
  flush(): void {
    if (this.timer) this.save();
  }

  clear(): void {
    this.summary = "";
    this.description = "";
    this.touched = true;
    this.save();
  }

  /** Forgets what is waiting, without writing it down. */
  drop(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.touched = true;
  }

  private async load(root: string): Promise<void> {
    try {
      const kept = await api.typedMessage(root);
      if (this.touched) return;
      this.summary = kept.summary;
      this.description = kept.description;
    } catch {
      // The field stays empty, as if nothing had been kept.
    }
  }

  private save(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    const { root, summary, description } = this;
    if (root === null) return;
    // The text is still in the field, so a failure is not worth a message.
    this.saving = this.saving.then(() => api.keepMessage(root, { summary, description })).catch(() => {});
  }
}

/** One for each repository, so that no screen or repository change loses it. */
class Drafts {
  private byRoot = new Map<string, Draft>();

  private listens = false;

  /** With the first draft, not while the modules still load: the mock imports this one. */
  private listen(): void {
    if (this.listens) return;
    this.listens = true;
    // Not on `pagehide`: a call from there does not arrive any more.
    void api.onClosing(() => {
      for (const draft of this.byRoot.values()) draft.flush();
    });
  }

  of(root: string): Draft {
    this.listen();
    let draft = this.byRoot.get(root);
    if (!draft) {
      draft = new Draft(root);
      this.byRoot.set(root, draft);
    }
    return draft;
  }

  /** Forgets all of them in memory only, like the end of the program. */
  clear(): void {
    for (const draft of this.byRoot.values()) draft.drop();
    this.byRoot.clear();
  }
}

export const drafts = new Drafts();
