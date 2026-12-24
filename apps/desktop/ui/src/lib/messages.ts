import type { ApiErrorData } from "./types";

/**
 * What the UI says for error kinds the user can act on, instead of git's own
 * text (which may suggest unsafe follow-ups such as `git branch -D`).
 */
export const KIND_MESSAGE: Record<string, string> = {
  rejected_non_fast_forward: "Remote has new commits — pull first",
  not_fully_merged: "This branch has commits that aren't merged. Merge it first — Barrage Gate never force-deletes.",
  diverged: "Your branch and the remote have both changed. Fast-forward isn't possible.",
  detached_head: "No branch is checked out, so there is nothing to pull into. Switch to a branch first.",
};

const FINISH_FILES = "in Changes discard those files, and delete the ones among them that are shown as new";

/** What to do next, added to the backend's text, which names the files or branches. */
const KIND_NEXT: Record<string, string> = {
  files_in_use: `Close that program. Then ${FINISH_FILES}.`,
  partly_updated: `To finish, ${FINISH_FILES}. Then pull again.`,
  no_upstream: "Publish the branch to put it on the remote.",
  branch_case_mismatch: "Windows can't keep two such names apart: use the existing one, or a different name.",
  nested_repository: "Leave that folder out, or move it out of this repository.",
};

/** The backend's text as a sentence of its own, followed by `next`. */
function withNext(message: string, next: string): string {
  const text = message.trim().replace(/\.$/, "");
  return `${text.charAt(0).toUpperCase()}${text.slice(1)}. ${next}`;
}

/** `busy` names the running operation of this app; `busy_elsewhere` (another program) says so itself. */
function busyMessage(message: string): string {
  if (/pull/i.test(message)) return "A pull is updating the working tree";
  if (/switch|worktree/i.test(message)) return "A branch switch is in progress";
  if (/commit/i.test(message)) return "A commit is in progress";
  if (/sync|network/i.test(message)) return "Another sync is running";
  return message;
}

/** The text to show for `err`: a known kind's own message, else the backend's. */
export function friendlyMessage(err: ApiErrorData): string {
  if (err.kind === "busy") return busyMessage(err.message);
  const next = KIND_NEXT[err.kind];
  if (next) return withNext(err.message, next);
  return KIND_MESSAGE[err.kind] ?? err.message;
}

/** `err` with its message replaced by [`friendlyMessage`] (for `toasts.error`). */
export function friendly(err: ApiErrorData): ApiErrorData {
  return { kind: err.kind, message: friendlyMessage(err) };
}

export type MessagePart =
  | { t: "text"; text: string }
  /** One or two names, kept in the sentence. */
  | { t: "name"; name: string }
  /** Many file names: one per line. `more` counts those the backend left out. */
  | { t: "files"; names: string[]; more: number };

/** Names in backticks, separated by commas, as the backend lists files. */
const NAMES = /`[^`]+`(?:, `[^`]+`)*(?: and (\d+) more)?/g;

/** Splits a message so that a long list of files can be shown as a list. */
export function messageParts(message: string): MessagePart[] {
  const parts: MessagePart[] = [];
  const text = (t: string) => {
    if (t) parts.push({ t: "text", text: t });
  };
  let at = 0;
  let afterList = false;
  // The punctuation that joined a list to its sentence means nothing below it.
  const plain = (t: string) => (afterList ? t.replace(/^[\s,:;.]+/, "") : t);
  for (const m of message.matchAll(NAMES)) {
    const names = [...m[0].matchAll(/`([^`]+)`/g)].map((n) => n[1]);
    text(plain(message.slice(at, m.index)));
    at = m.index + m[0].length;
    afterList = names.length > 2;
    if (afterList) parts.push({ t: "files", names, more: Number(m[1] ?? 0) });
    else {
      names.forEach((name, i) => {
        if (i > 0) text(", ");
        parts.push({ t: "name", name });
      });
      if (m[1]) text(` and ${m[1]} more`);
    }
  }
  text(plain(message.slice(at)));
  return parts;
}
