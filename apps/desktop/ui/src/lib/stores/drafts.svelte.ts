import * as api from "../api";
import type { Merging, TypedMessage } from "../types";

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
    const { summary, description } = this;
    // The text is still in the field, so a failure is not worth a message.
    this.saving = this.saving.then(() => this.keep({ summary, description })).catch(() => {});
  }

  protected async keep(message: TypedMessage): Promise<void> {
    if (this.root !== null) await api.keepMessage(this.root, message);
  }
}

/** The message of a merge that is not finished. It is kept with that merge, so it goes when the merge goes. */
class MergeDraft extends Draft {
  /** `repo`: which open it is for. The text must never reach the repository that is opened next. */
  constructor(
    public repo: number,
    readonly proposed: string,
    message: string,
  ) {
    super();
    const [summary = "", ...rest] = message.split("\n");
    this.summary = summary;
    this.description = rest.join("\n").trim();
  }

  protected async keep({ summary, description }: TypedMessage): Promise<void> {
    await api.keepMergeMessage(this.repo, description ? `${summary}\n\n${description}` : summary);
  }
}

/** One for each repository, so that no screen or repository change loses it. */
class Drafts {
  private byRoot = new Map<string, Draft>();
  private merges = new Map<string, MergeDraft>();

  private listens = false;

  /** With the first draft, not while the modules still load: the mock imports this one. */
  private listen(): void {
    if (this.listens) return;
    this.listens = true;
    // Not on `pagehide`: a call from there does not arrive any more.
    void api.onClosing(() => {
      this.flush();
    });
  }

  /** Writes down what is waiting, everywhere. */
  flush(): void {
    for (const draft of [...this.byRoot.values(), ...this.merges.values()]) draft.flush();
  }

  /** For the merge that is open in `root`: what the person made of its message, or what git proposed. */
  ofMerge({ root, generation }: { root: string; generation: number }, merging: Merging): Draft {
    this.listen();
    let draft = this.merges.get(root);
    if (draft?.proposed !== merging.message) {
      draft = new MergeDraft(generation, merging.message, merging.typed ?? merging.message);
      this.merges.set(root, draft);
    }
    // The same folder may have been opened again.
    draft.repo = generation;
    return draft;
  }

  /** No merge is open in `root` any more. */
  mergeEnded(root: string): void {
    this.merges.get(root)?.drop();
    this.merges.delete(root);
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
    for (const draft of [...this.byRoot.values(), ...this.merges.values()]) draft.drop();
    this.byRoot.clear();
    this.merges.clear();
  }
}

export const drafts = new Drafts();
