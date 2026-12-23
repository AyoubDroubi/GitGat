import type { ApiErrorData } from "./types";

/**
 * What the UI says for error kinds the user can act on, instead of git's own
 * text (which may suggest unsafe follow-ups such as `git branch -D`).
 */
export const KIND_MESSAGE: Record<string, string> = {
  rejected_non_fast_forward: "Remote has new commits — pull first",
  not_fully_merged: "This branch has commits that aren't merged. Merge it first — Barrage Gate never force-deletes.",
  diverged: "Your branch and the remote have both changed. Fast-forward isn't possible.",
};

/** `busy` names the running operation: a switch or a pull (worktree), a commit, or a sync. */
function busyMessage(message: string): string {
  if (/pull/i.test(message)) return "A pull is updating the working tree";
  if (/switch|worktree/i.test(message)) return "A branch switch is in progress";
  if (/commit/i.test(message)) return "A commit is in progress";
  return "Another sync is running";
}

/** The text to show for `err`: a known kind's own message, else the backend's. */
export function friendlyMessage(err: ApiErrorData): string {
  if (err.kind === "busy") return busyMessage(err.message);
  return KIND_MESSAGE[err.kind] ?? err.message;
}

/** `err` with its message replaced by [`friendlyMessage`] (for `toasts.error`). */
export function friendly(err: ApiErrorData): ApiErrorData {
  return { kind: err.kind, message: friendlyMessage(err) };
}
