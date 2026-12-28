import type { AffectedFile, ApiErrorData } from "./types";

/**
 * What the UI says for error kinds the user can act on, instead of git's own
 * text (which may suggest unsafe follow-ups such as `git branch -D`).
 */
export const KIND_MESSAGE: Record<string, string> = {
  repository_changed: "Another repository was opened, so nothing was done.",
  rejected_non_fast_forward: "The server has new commits. Pull first, then push again.",
  not_fully_merged: "This branch has commits that are not merged yet, so Gate keeps it: deleting it could lose them.",
  diverged:
    "You and the server both have new commits, and Gate could not look at how to join them. Run `git pull --no-rebase` in a terminal, in this folder.",
  detached_head: "No branch is checked out, so there is nothing to pull into. Switch to a branch first.",
};

/** What to do next, added to the backend's text, which names the files or branches. */
const KIND_NEXT: Record<string, string> = {
  no_upstream: "Publish the branch to put it on the remote.",
  branch_case_mismatch: "Windows can't keep two such names apart: use the existing one, or a different name.",
  conflicts: "Resolve the conflicts in those files, then mark each as resolved.",
  nested_repository: "Leave that folder out, or move it out of this repository.",
};

/** The content is exactly a version that git has, and not somebody's work. */
export const isLeftOver = (f: AffectedFile): boolean =>
  f.state === "previous" || f.state === "incoming" || f.state === "missing";
export const isRestorable = (f: AffectedFile): boolean => isLeftOver(f) && !f.isNew;

const count = (n: number, one: string, many: string) => (n === 1 ? `1 ${one}` : `${n} ${many}`);

/**
 * How to put files in order that a switch or pull did not. Never advises
 * giving up a file whose content is unknown: it may be somebody's own work.
 */
export function leftOverAdvice(files: AffectedFile[]): string[] {
  const unknown = files.filter((f) => f.state === "unknown").length;
  const restore = files.filter(isRestorable).length;
  const remove = files.filter((f) => isLeftOver(f) && f.isNew).length;
  const steps: string[] = [];
  if (files.some((f) => f.state === "inUse")) {
    const open = files.filter((f) => f.state === "inUse").length;
    steps.push(`Close the program that has the ${open === 1 ? "file" : "files"} open, then try again.`);
  }
  if (restore > 0) steps.push(`Restore ${count(restore, "left-over file", "left-over files")}.`);
  if (remove > 0) steps.push(`Delete ${count(remove, "new left-over file", "new left-over files")} in the folder yourself.`);
  if (unknown > 0) {
    steps.push(
      unknown === 1
        ? "1 file may hold somebody's own work: look at it before you change it."
        : `${unknown} files may hold somebody's own work: look at each before you change it.`,
    );
  }
  return steps;
}

/** What to do about one of those files, said beside it. */
export function leftOverStep(f: AffectedFile, staged: boolean): string {
  const todo =
    f.state === "unknown"
      ? "It may hold somebody's own work: look at it before you change it."
      : f.isNew
        ? "It is new: delete it in the folder yourself."
        : null;
  if (staged) return todo ? `It is staged: unstage it first. ${todo}` : "It is staged: unstage it, then restore it.";
  return todo ?? "Restore it.";
}

const isStopped = (err: ApiErrorData): boolean => err.kind === "files_in_use" || err.kind === "partly_updated";

/** A switch or pull stopped and left files that Changes lists until they are in order. */
export const leavesFiles = (err: ApiErrorData): boolean =>
  isStopped(err) && (err.files ?? []).some((f) => f.state !== "inUse");

/** The backend's text as a sentence of its own, followed by `next`. */
function withNext(message: string, next: string): string {
  const text = message.trim().replace(/[.:]$/, "");
  return `${text.charAt(0).toUpperCase()}${text.slice(1)}. ${next}`;
}

/** A toast names this many files; Changes shows them all. */
const NAMED = 3;

function nameSome(names: string[], more = 0): string {
  const rest = names.length - NAMED + more;
  return names.slice(0, NAMED).map((n) => `\`${n}\``).join(", ") + (rest > 0 ? ` and ${rest} more` : "");
}

/** Where the backend's text goes on to name files and explain them. */
const FILES_FOLLOW = / (?=git could not replace or remove |Not your changes, but left by it: |Changed too, )/;
const HELD = /git could not replace or remove ((?:`[^`]+`(?:, )?)+)(?: and (\d+) more)?/;

/** After `files_in_use` and `partly_updated`: what happened, which files, and one next step. */
function stoppedMessage(err: ApiErrorData): string {
  const files = err.files ?? [];
  if (files.length === 0) {
    const inUse = err.kind === "files_in_use";
    return withNext(err.message, inUse ? "Close that program, then try again." : "Look at the files in Changes first.");
  }
  const left = files.filter((f) => f.state !== "inUse");

  const told = HELD.exec(err.message);
  const held = told
    ? nameSome([...told[1].matchAll(/`([^`]+)`/g)].map((m) => m[1]), Number(told[2] ?? 0))
    : nameSome(files.filter((f) => f.state === "inUse").map((f) => f.path));
  const which = held ? `Probably open in another program: ${held}.` : `Not in place: ${nameSome(left.map((f) => f.path))}.`;

  const one = left.length === 1;
  let step = "try again";
  if (left.some((f) => f.state === "unknown")) {
    step = `look at ${one ? "it" : "each file"} in Changes before you change it`;
  } else if (left.length > 0) {
    const them = one ? "the file" : `the ${left.length} files`;
    step = left.every(isRestorable) ? `restore ${them} in Changes` : `put ${them} in order in Changes`;
  }
  const next = held ? `Close that program, then ${step}.` : `${step.charAt(0).toUpperCase()}${step.slice(1)}.`;
  return withNext(err.message.split(FILES_FOLLOW)[0], `${which} ${next}`);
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
  if (isStopped(err)) return stoppedMessage(err);
  const next = KIND_NEXT[err.kind];
  if (next) return withNext(err.message, next);
  return KIND_MESSAGE[err.kind] ?? err.message;
}

/** `err` with its message replaced by [`friendlyMessage`] (for `toasts.error`). */
export function friendly(err: ApiErrorData): ApiErrorData {
  return { ...err, message: friendlyMessage(err) };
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
    if (afterList) {
      const shown = parts.some((p) => p.t === "files" && p.names.join("\0") === names.join("\0"));
      // The files git could not replace are often exactly the ones left over.
      if (shown) {
        text("the same files");
        afterList = false;
      } else parts.push({ t: "files", names, more: Number(m[1] ?? 0) });
    } else {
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
