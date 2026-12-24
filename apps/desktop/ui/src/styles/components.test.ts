// Colours come from tokens.css only, so both themes reach every component.

import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const SRC = resolve(__dirname, "..");

function svelteFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return svelteFiles(path);
    return name.endsWith(".svelte") ? [path] : [];
  });
}

describe("component styles", () => {
  for (const file of svelteFiles(SRC)) {
    it(`${file.slice(SRC.length + 1)} has no hard-coded colours`, () => {
      const style = readFileSync(file, "utf8").match(/<style>([\s\S]*)<\/style>/)?.[1] ?? "";
      expect(style.match(/#[0-9a-f]{3,8}\b|rgba?\(/gi) ?? []).toEqual([]);
    });
  }

  it("the History details column scrolls (long commit messages)", () => {
    const style = readFileSync(join(SRC, "screens", "History.svelte"), "utf8");
    const details = style.match(/\.details \{([^}]*)\}/)?.[1] ?? "";
    expect(details).toMatch(/overflow-y:\s*auto/);
  });
});

describe("Assets force unlock", () => {
  it("reads as inert while disabled (fg-2, not the danger colour)", () => {
    const src = readFileSync(join(SRC, "screens", "Assets.svelte"), "utf8");
    const rule = src.match(/\.btn\.force:disabled \{([^}]*)\}/)?.[1] ?? "";
    expect(rule).toMatch(/color:\s*var\(--fg-2\)/);
  });
});

describe("Gate tokens over ad-hoc values (review round 1)", () => {
  it("GraphCanvas draws its overflow mark in the UI font and size from tokens, not Inter", () => {
    const src = readFileSync(join(SRC, "lib", "components", "GraphCanvas.svelte"), "utf8");
    expect(src).not.toMatch(/Inter/);
    expect(src).toMatch(/"--font-ui"/);
    expect(src).toMatch(/"--fs-xs"/);
  });

  it("lock tints use lock-*-soft, never a color-mix of a lock colour", () => {
    const offenders = svelteFiles(SRC).filter((f) => /color-mix\([^)]*--lock-/.test(readFileSync(f, "utf8")));
    expect(offenders.map((f) => f.slice(SRC.length + 1))).toEqual([]);
  });
});
