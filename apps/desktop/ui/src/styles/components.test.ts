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

describe("words on the screen", () => {
  it("say Reading and Close, never Loading or Dismiss", () => {
    const found = svelteFiles(SRC).flatMap((file) => {
      const markup = readFileSync(file, "utf8")
        .replace(/<(script|style)[\s\S]*?<\/\1>/g, "")
        .replace(/<!--[\s\S]*?-->/g, "");
      return (markup.match(/\b(Loading|Dismiss)\b.*/g) ?? []).map((words) => `${file.slice(SRC.length + 1)}: ${words}`);
    });
    expect(found).toEqual([]);
  });
});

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

describe("Repository files at 150% and in light", () => {
  const read = (...parts: string[]) => readFileSync(join(SRC, ...parts), "utf8");

  // The dialog scrolls when the window is low: its buttons must not scroll away.
  it.each([
    "AddRulesDialog",
    "AssetsNotice",
    "CloneDialog",
    "CopyRulesDialog",
    "CreateFileDialog",
    "EmptyFoldersDialog",
    "FreshCopyDialog",
    "LicenceDialog",
    "ProtectDialog",
    "RuleCheckDialog",
    "StartRepoDialog",
    "WhyIgnoredDialog",
  ])("%s keeps its buttons in sight, and covers no text with them", (name) => {
    const rule = read("lib", "components", `${name}.svelte`).match(/\n  \.actions \{([^}]*)\}/)?.[1] ?? "";
    expect(rule).toMatch(/position:\s*sticky/);
    // The browser measures from inside the padding of 20px: with 0 the bar stands on the last line.
    expect(rule).toMatch(/bottom:\s*-20px/);
    expect(rule).toMatch(/margin:\s*0 -20px -20px/);
    expect(rule).toMatch(/background:/);
  });

  it("keeps the place of a hidden heading, so that LOCK stands over its column", () => {
    const css = read("screens", "Assets.svelte");
    const narrow = css.slice(css.indexOf("@container (max-width: 860px)"), css.indexOf("@container (max-width: 640px)"));
    expect(narrow).toMatch(/\.thead \.change-head \{\s*overflow: hidden;\s*clip-path: inset\(50%\);/);
    expect(narrow.replace(/\.thead \.change-head \{[^}]*\}/, "")).not.toContain("change-head");
  });

  it.each(["Assets", "Branches", "GetBack", "RepoFiles", "Repositories", "Settings"])("the title of %s has the size of a page title", (name) => {
    const rule = read("screens", `${name}.svelte`).match(/\n  h1 \{([^}]*)\}/)?.[1] ?? "";
    expect(rule).toMatch(/font-size: var\(--fs-2xl\);/);
    expect(rule).toMatch(/font-weight: 750;/);
  });

  it("lets the count of commits give way in a narrow window, not the search", () => {
    const css = read("screens", "History.svelte");
    const count = css.match(/\n  \.count \{([^}]*)\}/)?.[1] ?? "";
    expect(count).toMatch(/flex: 0 1000 auto;/);
    expect(count).toMatch(/text-overflow: ellipsis;/);
    expect(css.match(/\n  \.find \{([^}]*)\}/)?.[1]).toMatch(/min-width: 180px;/);
  });

  it("draws every chosen box in the brand colour, not in the browser's blue", () => {
    const css = read("styles", "base.css");
    expect(css).toMatch(/input\[type="checkbox"\],\s*input\[type="radio"\] \{\s*accent-color: var\(--volt\)/);
  });

  it("does not stretch the round button of a licence, so that its focus ring is round", () => {
    expect(read("lib", "components", "LicenceDialog.svelte")).toMatch(/\.list input \{\s*flex: none;\s*align-self: flex-start;/);
  });

  it("keeps the second line of a chosen branch readable: fg-2 has only 4.21:1 on bg-3 in light", () => {
    expect(read("lib", "components", "BranchRow.svelte")).toMatch(/\.row\.selected \.meta \{\s*color: var\(--fg-1\)/);
  });

  it.each(["dark", "light"])("the red button of Stop tracking can be read in %s", (theme) => {
    const [dark, light] = read("styles", "tokens.css").split(/\[data-theme="light"\]/);
    const token = (name: string) => {
      const at = (css: string) => css.match(new RegExp(`--${name}:\\s*(#[0-9a-f]{6})`))?.[1];
      return (theme === "light" ? at(light) : undefined) ?? at(dark)!;
    };
    const luminance = (hex: string) => {
      const [r, g, b] = [1, 3, 5]
        .map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255)
        .map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const contrast = (a: string, b: string) => {
      const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
      return (high + 0.05) / (low + 0.05);
    };
    const style = read("screens", "RepoFiles.svelte");
    const rules = [...style.matchAll(/\n  \.danger[^{]*\{([^}]*)\}/g)].map((m) => m[1]).join("");
    const ground = rules.match(/background: var\(--([\w-]+)\)/)?.[1] ?? "bg-3";
    expect(contrast(token("err"), token(ground))).toBeGreaterThanOrEqual(4.5);
  });
});
