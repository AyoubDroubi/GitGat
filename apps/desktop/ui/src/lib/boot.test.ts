import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { THEME_CACHE_KEY } from "./theme.svelte";

const BOOT = readFileSync(resolve(__dirname, "../../public/theme-boot.js"), "utf8");
const HTML = readFileSync(resolve(__dirname, "../../index.html"), "utf8");

function runBoot(): void {
  // A classic script, as the browser runs it from <head>.
  new Function(BOOT)();
}

describe("theme-boot.js (runs before the CSS and the app)", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    localStorage.clear();
    delete document.documentElement.dataset.theme;
  });

  it("uses the cached theme", () => {
    localStorage.setItem(THEME_CACHE_KEY, "light");
    runBoot();
    expect(document.documentElement.dataset.theme).toBe("light");
  });

  it("defaults to dark with no cache or an unknown value", () => {
    runBoot();
    expect(document.documentElement.dataset.theme).toBe("dark");
    localStorage.setItem(THEME_CACHE_KEY, "purple");
    runBoot();
    expect(document.documentElement.dataset.theme).toBe("dark");
  });

  it("defaults to dark when storage throws", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("SecurityError");
    });
    runBoot();
    expect(document.documentElement.dataset.theme).toBe("dark");
  });

  it("is a blocking same-origin script placed before any stylesheet or module", () => {
    const at = HTML.indexOf('<script src="/theme-boot.js"></script>');
    expect(at).toBeGreaterThan(-1);
    expect(at).toBeLessThan(HTML.indexOf('type="module"'));
    expect(HTML.slice(0, at)).not.toMatch(/<link[^>]+stylesheet/);
  });
});
