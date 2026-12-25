/** A commit message that is being written. */
export class Draft {
  summary = $state("");
  description = $state("");

  clear(): void {
    this.summary = "";
    this.description = "";
  }
}

/** One for each repository, so that no screen or repository change loses it. */
class Drafts {
  private byRoot = new Map<string, Draft>();

  of(root: string): Draft {
    let draft = this.byRoot.get(root);
    if (!draft) {
      draft = new Draft();
      this.byRoot.set(root, draft);
    }
    return draft;
  }

  clear(): void {
    this.byRoot.clear();
  }
}

export const drafts = new Drafts();
