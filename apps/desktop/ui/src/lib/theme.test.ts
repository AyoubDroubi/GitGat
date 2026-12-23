import { beforeEach, describe, expect, it } from "vitest";
import { failMock, mockCalls, resetMock } from "./mock";
import * as api from "./api";
import { theme } from "./theme.svelte";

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

  it("falls back to dark when nothing is stored or the read fails", async () => {
    await theme.init();
    expect(document.documentElement.dataset.theme).toBe("dark");
    failMock("get_setting", { kind: "sqlite", message: "database is locked" });
    await theme.init();
    expect(theme.current).toBe("dark");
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
});
