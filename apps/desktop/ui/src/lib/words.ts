// Which words of a changed line are different. Shows nothing by itself.

/** A piece of a line; `changed` pieces are not in the other line. */
export interface Piece {
  text: string;
  changed: boolean;
}

/** Longer lines are not compared: the time grows with both lengths. */
const MOST_WORDS = 400;
/** With less of the shorter line in common, marks would only be noise. */
const LEAST_IN_COMMON = 0.3;

const wordsOf = (line: string) => line.match(/[\p{L}\p{N}_]+|\s+|[^\p{L}\p{N}_\s]/gu) ?? [];
const weight = (words: string[]) => words.reduce((sum, w) => sum + w.trim().length, 0);

function pieces(words: string[], isSame: boolean[]): Piece[] {
  const out: Piece[] = [];
  words.forEach((text, i) => {
    const last = out.at(-1);
    if (last && last.changed === !isSame[i]) last.text += text;
    else out.push({ text, changed: !isSame[i] });
  });
  return out;
}

/** The pieces of both lines, or `null` where marks would not help. */
export function changedWords(before: string, after: string): { before: Piece[]; after: Piece[] } | null {
  if (before === after) return null;
  const [a, b] = [wordsOf(before), wordsOf(after)];
  if (a.length === 0 || b.length === 0 || a.length > MOST_WORDS || b.length > MOST_WORDS) return null;
  // The longest common row of words, from the end.
  const width = b.length + 1;
  const best = new Uint16Array((a.length + 1) * width);
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      best[i * width + j] = a[i] === b[j] ? best[(i + 1) * width + j + 1] + 1 : Math.max(best[(i + 1) * width + j], best[i * width + j + 1]);
  const inA = a.map(() => false);
  const inB = b.map(() => false);
  for (let i = 0, j = 0; i < a.length && j < b.length; ) {
    if (a[i] === b[j]) inA[i++] = inB[j++] = true;
    else if (best[(i + 1) * width + j] >= best[i * width + j + 1]) i++;
    else j++;
  }
  const shorter = Math.min(weight(a), weight(b));
  if (shorter > 0 && weight(a.filter((_, i) => inA[i])) / shorter < LEAST_IN_COMMON) return null;
  return { before: pieces(a, inA), after: pieces(b, inB) };
}

/** A place in the shown lines where the searched text begins. */
export interface Found {
  line: number;
  at: number;
}

/** Every place of `text`, without regard to upper and lower case. */
export function findIn(lines: string[], text: string): Found[] {
  if (text === "") return [];
  const wanted = new RegExp(text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
  return lines.flatMap((l, line) => [...l.matchAll(wanted)].map((m) => ({ line, at: m.index })));
}

/** A piece of a line as it is drawn. */
export interface Segment extends Piece {
  /** Part of a place that the search found; `now` is the one it stands at. */
  hit: "" | "hit" | "now";
}

/** The line in pieces: which words changed, and where the search found something. */
export function segments(text: string, words: Piece[] | null, hits: { at: number; now: boolean }[], length: number): Segment[] {
  const pieces = words ?? [{ text, changed: false }];
  if (hits.length === 0) return pieces.map((p) => ({ ...p, hit: "" }));
  const out: Segment[] = [];
  let start = 0;
  for (const piece of pieces) {
    const end = start + piece.text.length;
    let from = start;
    for (const h of hits) {
      const [a, b] = [Math.max(from, h.at), Math.min(end, h.at + length)];
      if (a >= b) continue;
      if (a > from) out.push({ text: text.slice(from, a), changed: piece.changed, hit: "" });
      out.push({ text: text.slice(a, b), changed: piece.changed, hit: h.now ? "now" : "hit" });
      from = b;
    }
    if (from < end) out.push({ text: text.slice(from, end), changed: piece.changed, hit: "" });
    start = end;
  }
  return out;
}
