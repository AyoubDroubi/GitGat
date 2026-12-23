import { beforeEach, describe, expect, it, vi } from "vitest";
import { failMock, holdMock, mockCalls, resetMock } from "./mock";
import * as api from "./api";
import { THEME_CACHE_KEY, theme } from "./theme.svelte";

describe("theme", () => {
  beforeEach(() => {
    resetMock();
    theme.apply("dark");
  });

  it("starts from the stored setting", async () => {
    await api.setSetting("theme", "light");
    await theme.init();
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(theme.current).toBe("light");
  });

  it("falls back to dark when nothing (or something unknown) is stored", async () => {
    theme.apply("light");
    await theme.init();
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(localStorage.getItem(THEME_CACHE_KEY)).toBe("dark");
  });

  it("keeps the cached theme when the stored setting cannot be read", async () => {
    theme.apply("light");
    failMock("get_setting", { kind: "sqlite", message: "database is locked" });
    await theme.init();
    expect(theme.current).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(localStorage.getItem(THEME_CACHE_KEY)).toBe("light");
  });

  it("set applies at once and persists through setSetting", async () => {
    mockCalls.length = 0;
    await theme.set("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(mockCalls).toContainEqual({ command: "set_setting", args: { key: "theme", value: "light" } });
  });

  it("the mock backend only accepts the allowlisted key and values", async () => {
    await expect(api.setSetting("theme", "purple")).rejects.toMatchObject({ kind: "invalid_input" });
    await expect(api.setSetting("token" as "theme", "x")).rejects.toMatchObject({ kind: "invalid_input" });
  });

  it("mirrors every applied theme to the boot cache", () => {
    theme.apply("light");
    expect(localStorage.getItem(THEME_CACHE_KEY)).toBe("light");
    theme.apply("dark");
    expect(localStorage.getItem(THEME_CACHE_KEY)).toBe("dark");
  });

  it("a storage that throws never breaks applying a theme", () => {
    const spy = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("QuotaExceeded");
    });
    theme.apply("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    spy.mockRestore();
  });

  it("a failed older write does not undo a newer choice", async () => {
    const release = holdMock("set_setting");
    failMock("set_setting", { kind: "sqlite", message: "database is locked" });
    const a = theme.set("light"); // fails
    const b = theme.set("dark");
    const c = theme.set("light"); // the user's last choice
    release();
    await Promise.all([a, b, c]);
    expect(theme.current).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
  });
});
