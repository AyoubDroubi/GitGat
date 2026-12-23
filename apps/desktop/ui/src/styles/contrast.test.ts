// Every text/background pair the screens use must reach WCAG AA (4.5:1) in
// both themes. Translucent backgrounds are composited over the surface they
// sit on.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(resolve(__dirname, "tokens.css"), "utf8");

function block(selector: string): string {
  const start = css.indexOf(selector);
  if (start < 0) return "";
  const open = css.indexOf("{", start);
  return css.slice(open + 1, css.indexOf("}", open));
}

function vars(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out[m[1]] = m[2].trim();
  return out;
}

type Rgba = [number, number, number, number];

function parse(value: string): Rgba {
  const hex = value.match(/^#([0-9a-f]{6})$/i);
  if (hex) {
    const n = parseInt(hex[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255, 1];
  }
  const rgba = value.match(/^rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)$/);
  if (rgba) return [Number(rgba[1]), Number(rgba[2]), Number(rgba[3]), Number(rgba[4])];
  throw new Error(`unsupported colour ${value}`);
}

function over(top: Rgba, base: Rgba): Rgba {
  const a = top[3];
  return [0, 1, 2].map((i) => top[i] * a + base[i] * (1 - a)).concat(1) as Rgba;
}

function luminance([r, g, b]: Rgba): number {
  const lin = (c: number) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

function ratio(a: Rgba, b: Rgba): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

const dark = vars(block(":root"));
const themes: Record<string, Record<string, string>> = {
  dark,
  light: { ...dark, ...vars(block('[data-theme="light"]')) },
};

const SURFACES = ["--ground", "--panel", "--rail", "--surface"];

/** [text token, background token, base token for a translucent background]. */
const pairs: [string, string, string?][] = [
  ...["--text", "--text-2", "--text-3", "--text-4"].flatMap((t) => SURFACES.map((s) => [t, s] as [string, string])),
  ["--text", "--surface-raised"],
  ["--text-2", "--surface-raised"],
  ["--text-3", "--surface-raised"],
  ["--text", "--row-selected"],
  ["--text", "--nav-active"],
  ["--text-2", "--nav-active"],
  ["--text-3", "--nav-active"],
  ["--text", "--toggle-active"],
  ["--text-4", "--stale-bg"],
  ["--text", "--field"],
  ...["--added", "--deleted", "--modified"].flatMap((t) =>
    ["--panel", "--surface", "--row-selected", "--ground"].map((s) => [t, s] as [string, string]),
  ),
  ...["--signal-text", "--signal-hover"].flatMap((t) => SURFACES.map((s) => [t, s] as [string, string])),
  ["--on-signal", "--primary"],
  ["--on-signal", "--primary-hover"],
  ["--on-signal", "--deleted"],
  ["--lock-mine-text", "--lock-mine-bg", "--surface"],
  ["--lock-mine-text", "--lock-mine-bg", "--panel"],
  ["--lock-theirs-text", "--lock-theirs-bg", "--surface"],
  ["--lock-theirs-text", "--lock-theirs-bg", "--panel"],
  ["--lock-theirs-text", "--rail"],
  ["--lock-mine-text", "--rail"],
  ["--diff-added-text", "--diff-added-bg", "--ground"],
  ["--diff-deleted-text", "--diff-deleted-bg", "--ground"],
  ["--text", "--diff-added-bg", "--ground"],
  ["--text", "--diff-deleted-bg", "--ground"],
  // Review round 1: surfaces the Locks/Rail/Branches screens add.
  ["--signal-hover", "--repo-tile"],
  ["--lock-theirs-text", "--lock-theirs-row", "--panel"],
  ["--text", "--lock-theirs-row", "--panel"],
  ["--text-3", "--lock-theirs-row", "--panel"],
  ["--text-4", "--lock-theirs-row", "--panel"],
  ["--lock-theirs-text", "--lock-theirs-bg", "--ground"],
  ["--lock-mine-text", "--lock-mine-bg", "--row-selected"],
  ["--lock-theirs-text", "--lock-theirs-bg", "--row-selected"],
  ["--lock-theirs-text", "--ground"],
];

for (const [name, t] of Object.entries(themes)) {
  describe(`${name} theme contrast`, () => {
    for (const [fg, bg, base] of pairs) {
      it(`${fg} on ${bg} is at least 4.5:1`, () => {
        expect(t[fg], `${fg} missing`).toBeDefined();
        expect(t[bg], `${bg} missing`).toBeDefined();
        let back = parse(t[bg]);
        if (back[3] < 1) back = over(back, parse(t[base ?? "--ground"]));
        const value = ratio(parse(t[fg]), back);
        expect(value, `${fg} ${t[fg]} on ${bg} ${t[bg]} = ${value.toFixed(2)}`).toBeGreaterThanOrEqual(4.5);
      });
    }
  });
}

describe("light theme", () => {
  const light = vars(block('[data-theme="light"]'));
  // Every dark token is redefined, so nothing dark leaks into light mode.
  for (const name of Object.keys(dark).filter((n) => !n.startsWith("--radius") && !n.startsWith("--font"))) {
    it(`redefines ${name}`, () => expect(light[name]).toBeDefined());
  }
});

/** Non-text indicators (WCAG 1.4.11): at least 3:1 against what they sit on. */
const indicators: [string, string][] = [["--status-off", "--rail"]];

for (const [name, t] of Object.entries(themes)) {
  describe(`${name} theme non-text contrast`, () => {
    for (const [fg, bg] of indicators) {
      it(`${fg} on ${bg} is at least 3:1`, () => {
        const value = ratio(parse(t[fg]), parse(t[bg]));
        expect(value, `${fg} ${t[fg]} on ${bg} ${t[bg]} = ${value.toFixed(2)}`).toBeGreaterThanOrEqual(3);
      });
    }
  });
}
