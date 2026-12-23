import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(resolve(__dirname, "tokens.css"), "utf8");

function block(selector: string): string {
  const start = css.indexOf(selector);
  if (start < 0) return "";
  const open = css.indexOf("{", start);
  const close = css.indexOf("}", open);
  return css.slice(open + 1, close);
}

function vars(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) {
    out[m[1]] = m[2].trim();
  }
  return out;
}

const dark = vars(block(":root"));
const light = vars(block('[data-theme="light"]'));

const darkTokens: Record<string, string> = {
  "--ground": "#0E1116",
  "--rail": "#12161C",
  "--panel": "#10141A",
  "--surface": "#151A21",
  "--surface-raised": "#1B212A",
  "--line": "#222A34",
  "--line-strong": "#262E39",
  "--text": "#E6EAF0",
  "--text-2": "#B7C1CD",
  "--text-3": "#9AA6B5",
  "--text-4": "#8792A1",
  "--signal": "#5EC4B6",
  "--signal-hover": "#8ADBD0",
  "--lock-mine": "#6EA8FE",
  "--lock-mine-text": "#9EC6FF",
  "--lock-theirs": "#F0A35E",
  "--lock-theirs-text": "#F5B77D",
  "--added": "#3FB950",
  "--deleted": "#F47067",
  "--modified": "#E3B341",
  "--row-selected": "#1B2530",
};

describe("tokens.css dark theme", () => {
  for (const [name, hex] of Object.entries(darkTokens)) {
    it(`${name} is ${hex}`, () => {
      expect(dark[name]?.toUpperCase()).toBe(hex);
    });
  }

  it("defines radii", () => {
    expect(dark["--radius-badge"]).toBe("6px");
    expect(dark["--radius-control"]).toBe("8px");
    expect(dark["--radius-panel"]).toBe("12px");
  });
});

describe("tokens.css light theme", () => {
  const expected: Record<string, string> = {
    "--ground": "#F7F8FA",
    "--surface": "#FFFFFF",
    "--text": "#1A2028",
    "--signal": "#0F8A7C",
  };
  for (const [name, hex] of Object.entries(expected)) {
    it(`overrides ${name} with ${hex}`, () => {
      expect(light[name]?.toUpperCase()).toBe(hex);
    });
  }
});
