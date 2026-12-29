import type { ChangeEntry } from "./types";

/** From here on the length of a summary is shown. */
export const COUNT_FROM = 60;
/** Longer ones are cut in most lists of commits. */
export const LONG_SUMMARY = 72;

const nameOf = (path: string) => {
  const file = path.slice(path.lastIndexOf("/") + 1);
  const dot = file.lastIndexOf(".");
  return dot > 0 ? file.slice(0, dot) : file;
};

/** A summary made from the names of the staged files. */
export function suggestSummary(staged: Pick<ChangeEntry, "path" | "staged">[]): string | null {
  if (staged.length === 0) return null;
  const all = (letter: string) => staged.every((e) => e.staged === letter);
  const verb = all("A") ? "Add" : all("D") ? "Delete" : "Update";
  // A level and its data file count once.
  const names = [...new Set(staged.map((e) => nameOf(e.path)))];
  const [first, second] = names;
  if (names.length === 1) return `${verb} ${first}`;
  if (names.length === 2) return `${verb} ${first} and ${second}`;
  return `${verb} ${first} and ${names.length - 1} more`;
}

/** First line and the rest of a message, as the two fields hold them. */
export function splitMessage(message: string): { summary: string; description: string } {
  const [summary, ...rest] = message.replace(/\r\n?/g, "\n").trim().split("\n");
  return { summary: summary.trim(), description: rest.join("\n").trim() };
}

/** The word after an `@` that ends at `caret`: where it starts, and its letters. */
export function wordAt(text: string, caret: number): { from: number; part: string } | null {
  // Not inside a word: that is an e-mail address.
  const found = /(?:^|[\s(«"'،,:])@([\p{L}\p{N}\p{M}_.-]*)$/u.exec(text.slice(0, caret));
  return found ? { from: caret - found[1].length - 1, part: found[1] } : null;
}

const plain = (text: string) => text.normalize("NFC").toLowerCase();

/** Names of `paths`, without the ending, that hold `part`: those that begin with it first. */
export function namesWith(paths: readonly string[], part: string, most = 6): string[] {
  const wanted = plain(part);
  const names = new Set(paths.map((p) => p.slice(p.lastIndexOf("/") + 1).replace(/(.)\.[^.]+$/, "$1")));
  const found = [...names].filter((n) => plain(n).includes(wanted));
  const starts = (n: string) => plain(n).startsWith(wanted) || plain(n).includes("_" + wanted);
  return [...found.filter(starts), ...found.filter((n) => !starts(n))].slice(0, most);
}
