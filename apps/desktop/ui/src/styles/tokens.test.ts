// tokens.css is the Barrage Gate design system: Barrage core (Ink & Volt)
// plus the Gate layer. These tests pin the core values, fail on any variable
// the UI uses that tokens.css doesn't define, and check that every text pair
// the screens really use reaches WCAG AA (4.5:1) and every indicator 3:1, in
// both themes. Translucent layers are composited over what they sit on.

import { readdirSync, readFileSync } from "node:fs";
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

/** Follows `var(--x)` aliases (Gate tokens are aliases of core ones). */
function resolveAll(theme: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = {};
  const get = (name: string, depth = 0): string => {
    const value = theme[name];
    if (value === undefined) throw new Error(`${name} is not defined`);
    const alias = value.match(/^var\((--[\w-]+)\)$/);
    if (!alias) return value;
    if (depth > 8) throw new Error(`${name}: alias loop`);
    return get(alias[1], depth + 1);
  };
  for (const name of Object.keys(theme)) out[name] = get(name);
  return out;
}

const darkRaw = vars(block(":root"));
const lightRaw = vars(block('[data-theme="light"]'));
const dark = resolveAll(darkRaw);
const light = resolveAll({ ...darkRaw, ...lightRaw });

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

function luminance([r, g, b]: Rgba): number {
  const lin = (c: number) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** Contrast of `fg` on `layers` (bottom first; translucent ones blended over the ones below). */
function contrast(theme: Record<string, string>, fg: string, layers: string[]): number {
  for (const name of [fg, ...layers]) expect(theme[name], `${name} missing`).toBeDefined();
  const ground = layers
    .map((name) => parse(theme[name]))
    .reduce((below, top) => below.map((v, i) => (i === 3 ? 1 : top[i] * top[3] + v * (1 - top[3]))) as Rgba);
  expect(ground[3], `${layers[0]} must be opaque`).toBe(1);
  let front = parse(theme[fg]);
  if (front[3] < 1) front = front.map((v, i) => (i === 3 ? 1 : v * front[3] + ground[i] * (1 - front[3]))) as Rgba;
  const [hi, lo] = [luminance(front), luminance(ground)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe("tokens.css", () => {
  it("carries the Barrage core in both themes", () => {
    expect(dark["--bg-app"]).toBe("#07080d");
    expect(dark["--bg-0"]).toBe("#0a0c13");
    expect(dark["--fg-0"]).toBe("#f3f4f9");
    expect(dark["--volt"]).toBe("#ffd23f");
    expect(dark["--volt-ink"]).toBe("#181300");
    expect(light["--bg-app"]).toBe("#e9e5d8");
    expect(light["--fg-0"]).toBe("#1a1912");
    expect(light["--volt-text"]).toBe("#8f5e00");
    expect(light["--diff-modified"]).toBe("#855900");
  });

  it("defines radii, spacing and type", () => {
    expect(dark["--r-xs"]).toBe("4px");
    expect(dark["--r-sm"]).toBe("6px");
    expect(dark["--r-md"]).toBe("9px");
    expect(dark["--r-lg"]).toBe("14px");
    expect(dark["--r-pill"]).toBe("11px");
    expect(dark["--space-8"]).toBe("8px");
    expect(dark["--fs-md"]).toBe("13px");
    expect(dark["--fs-xl"]).toBe("19px");
    expect(dark["--font-ui"]).toMatch(/^"Space Grotesk Variable".*"IBM Plex Sans Arabic"/);
    expect(dark["--font-display"]).toMatch(/^"Bricolage Grotesque Variable"/);
    expect(dark["--font-mono"]).toMatch(/^"JetBrains Mono Variable"/);
  });

  it("keeps the Gate layer as aliases of core where the design system says so", () => {
    expect(darkRaw["--graph-ground"]).toBe("var(--bg-0)");
    expect(darkRaw["--graph-lane-1"]).toBe("var(--volt)");
    expect(lightRaw["--graph-lane-1"]).toBe("var(--volt-text)");
    expect(darkRaw["--ref-local-soft"]).toBe("var(--lock-mine-soft)");
    expect(darkRaw["--lock-lockable"]).toBe("var(--fg-2)");
    expect(darkRaw["--status-added"]).toBe("var(--diff-added)");
  });

  it("has none of the old Graphite & Signal names", () => {
    const old = ["--ground", "--rail", "--panel", "--surface", "--text", "--signal", "--primary", "--added", "--radius-control"];
    for (const name of old) expect(darkRaw[name], name).toBeUndefined();
  });

  it("redefines every themed colour in light, so nothing dark leaks into light mode", () => {
    // Same in both themes on purpose: volt and its ink, the gradient, and aliases.
    const shared = new Set(["--volt", "--volt-2", "--volt-ink", "--grad-volt"]);
    const themed = Object.entries(darkRaw).filter(
      ([name, value]) => /^(#|rgba)/.test(value) && !shared.has(name),
    );
    for (const [name] of themed) expect(lightRaw[name], name).toBeDefined();
  });

  it("defines every variable the UI uses (incl. names in quoted strings, like the graph lanes)", () => {
    const src = resolve(__dirname, "..");
    const missing: string[] = [];
    for (const file of readdirSync(src, { recursive: true }) as string[]) {
      if (!/\.(svelte|css)$/.test(file)) continue;
      const text = readFileSync(resolve(src, file), "utf8");
      for (const m of text.matchAll(/var\((--[\w-]+)|["'](--[\w-]+)["']/g)) {
        const name = m[1] ?? m[2];
        if (!(name in darkRaw)) missing.push(`${file}: ${name}`);
      }
    }
    expect(missing).toEqual([]);
  });

  it("the graph reads only Gate lane tokens (plus the UI type tokens for its overflow mark)", () => {
    const graph = readFileSync(resolve(__dirname, "../lib/components/GraphCanvas.svelte"), "utf8");
    const names = [...graph.matchAll(/"(--[\w-]+)"/g)].map((m) => m[1]);
    expect(names.filter((n) => n !== "--font-ui" && n !== "--fs-xs")).toEqual([
      "--graph-lane-1",
      "--graph-lane-2",
      "--graph-lane-3",
      "--graph-lane-4",
      "--graph-ground",
    ]);
  });
});

const SURFACES = ["--bg-0", "--bg-1", "--bg-2"];

/** Text pairs the screens use, as [text, bottom layer, …upper layers]. */
const pairs: string[][] = [
  // Body text and labels on every surface they sit on.
  ...["--fg-0", "--fg-1", "--fg-2"].flatMap((t) => SURFACES.map((s) => [t, s])),
  ["--fg-0", "--bg-app"],
  ["--fg-0", "--bg-3"],
  ["--fg-1", "--bg-3"],
  ["--fg-0", "--bg-4"],
  ["--fg-1", "--bg-4"],
  // Rows: hover and the selected row (lists sit on bg-0).
  ["--fg-0", "--bg-0", "--hover-soft"],
  ["--fg-2", "--bg-0", "--hover-soft"],
  ["--fg-0", "--bg-0", "--volt-soft"],
  ["--fg-1", "--bg-0", "--volt-soft"],
  ["--fg-2", "--bg-0", "--volt-soft"],
  ["--fg-0", "--bg-1", "--volt-soft"],
  // History: the folder of the selected file.
  ["--fg-1", "--bg-1", "--volt-soft"],
  // Changes: "2 with conflicts", and "Left over" on a plain, pointed and selected row.
  ["--warn-text", "--bg-0"],
  ["--warn-text", "--bg-1"],
  ["--warn-text", "--bg-0", "--hover-soft"],
  ["--warn-text", "--bg-0", "--volt-soft"],
  // Volt as text: focus-adjacent labels, current-branch label, the Rail repo tile.
  ...SURFACES.map((s) => ["--volt-text", s]),
  ["--volt-text", "--bg-0", "--volt-soft"],
  ["--volt-text", "--bg-2", "--volt-soft"],
  // Text on volt: primary buttons, Rail mark and count pill (both gradient ends).
  ["--volt-ink", "--volt"],
  ["--volt-ink", "--volt-2"],
  // primary-soft (Push, Publish): fg-0 label on volt-soft over the top bar and rows.
  ["--fg-0", "--bg-1", "--volt-soft"],
  ["--fg-0", "--bg-0", "--volt-soft", "--volt-soft"],
  // Danger: solid button, error text, field error, toasts.
  ["--bg-2", "--err"],
  ["--err", "--bg-0"],
  ["--fg-0", "--bg-1", "--err-soft"],
  ["--fg-0", "--bg-2"],
  // Banners: Changes and Assets lockability (warn / info), Repositories missing badge.
  ["--fg-0", "--bg-0", "--warn-soft"],
  ["--fg-0", "--bg-0", "--info-soft"],
  ["--fg-0", "--bg-2", "--info-soft"],
  // Lock badges (Changes, Assets).
  ["--lock-mine-text", "--bg-0"],
  ["--lock-mine-text", "--bg-1"],
  ["--lock-theirs-text", "--bg-0"],
  ["--lock-theirs-text", "--bg-1"],
  ["--lock-stale-text", "--bg-0"],
  ["--lock-mine-text", "--bg-0", "--lock-mine-soft"],
  ["--lock-mine-text", "--bg-0", "--volt-soft", "--lock-mine-soft"],
  ["--lock-theirs-text", "--bg-0", "--lock-theirs-soft"],
  ["--lock-theirs-text", "--bg-0", "--volt-soft", "--lock-theirs-soft"],
  ["--lock-stale-text", "--bg-0", "--lock-stale-soft"],
  ["--lock-stale-text", "--bg-0", "--volt-soft", "--lock-stale-soft"],
  ["--lock-lockable-text", "--bg-0"],
  ["--lock-lockable-text", "--bg-0", "--volt-soft"],
  // Status letters: Changes and Assets rows (bg-0); commit files in History details (bg-1,
  // committed files are never untracked).
  ...["--status-added", "--status-modified", "--status-deleted", "--status-renamed", "--status-untracked"].flatMap(
    (t) => [
      [t, "--bg-0"],
      [t, "--bg-0", "--volt-soft"],
    ],
  ),
  ...["--status-added", "--status-modified", "--status-deleted", "--status-renamed"].flatMap((t) => [
    [t, "--bg-1"],
    [t, "--bg-1", "--volt-soft"],
  ]),
  // Diff lines.
  ["--fg-1", "--bg-0"],
  ["--diff-added-text", "--bg-0", "--diff-added-soft"],
  ["--diff-deleted-text", "--bg-0", "--diff-deleted-soft"],
  // Ref chips on history rows (plain and selected).
  ["--ref-head-text", "--bg-0", "--ref-head-soft"],
  ["--ref-head-text", "--bg-0", "--volt-soft", "--ref-head-soft"],
  ["--ref-local-text", "--bg-0", "--ref-local-soft"],
  ["--ref-local-text", "--bg-0", "--volt-soft", "--ref-local-soft"],
  ["--ref-remote-text", "--ref-remote-soft"],
  ["--ref-remote-text", "--ref-tag-soft"],
];

/** Non-text indicators (WCAG 1.4.11): at least 3:1 against what they sit on. */
const indicators: string[][] = [
  // Focus ring.
  ...SURFACES.map((s) => ["--volt-text", s]),
  ["--volt-text", "--bg-3"],
  // Lock badge outlines and the owner icon.
  ...["--lock-mine", "--lock-theirs", "--lock-stale", "--lock-lockable"].flatMap((t) => [
    [t, "--bg-0"],
    [t, "--bg-1"],
  ]),
  // Graph lanes and their ground.
  ...["--graph-lane-1", "--graph-lane-2", "--graph-lane-3", "--graph-lane-4"].map((t) => [t, "--graph-ground"]),
  // Status icons next to their words: banners, Settings results, toasts.
  ["--warn", "--bg-0", "--warn-soft"],
  ["--info", "--bg-0", "--info-soft"],
  ["--warn", "--bg-1"],
  ["--ok", "--bg-1"],
  ["--err", "--bg-1"],
  ["--err", "--bg-2"],
  // Lock service status dot in the rail footer; Keeper tile icon.
  ["--fg-2", "--bg-1"],
  ["--fg-2", "--bg-3"],
];

describe.each([
  ["dark", dark],
  ["light", light],
])("contrast, %s theme", (_, theme) => {
  it.each(pairs.map((p) => [`${p[0]} on ${p.slice(1).join(" + ")}`, p] as const))(
    "%s reads at 4.5:1",
    (_, [fg, ...layers]) => {
      const value = contrast(theme, fg, layers);
      expect(value, `${fg} on ${layers.join("+")} = ${value.toFixed(2)}`).toBeGreaterThanOrEqual(4.5);
    },
  );

  it.each(indicators.map((p) => [`${p[0]} on ${p.slice(1).join(" + ")}`, p] as const))(
    "%s shows at 3:1",
    (_, [fg, ...layers]) => {
      const value = contrast(theme, fg, layers);
      expect(value, `${fg} on ${layers.join("+")} = ${value.toFixed(2)}`).toBeGreaterThanOrEqual(3);
    },
  );
});
