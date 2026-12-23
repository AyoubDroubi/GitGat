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

describe("Locks force unlock", () => {
  it("reads as inert while disabled (text-4, not the warning colour)", () => {
    const src = readFileSync(join(SRC, "screens", "Locks.svelte"), "utf8");
    const rule = src.match(/\.btn\.force:disabled \{([^}]*)\}/)?.[1] ?? "";
    expect(rule).toMatch(/color:\s*var\(--text-4\)/);
  });
});
