import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { unmount } from "svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { holdMock, resetMock } from "./mock";
import { start } from "./start";
import { theme } from "./theme.svelte";

describe("start", () => {
  beforeEach(() => {
    resetMock();
    localStorage.clear();
  });

  it("mounts the app at once while the stored theme is still being read", async () => {
    const release = holdMock("get_setting");
    const target = document.createElement("div");
    document.body.append(target);
    const app = start(target);
    expect(target.querySelector("nav[aria-label='Main']")).not.toBeNull();
    // The Store answer arrives later and reconciles the theme.
    const { setSetting } = await import("./api");
    release();
    await setSetting("theme", "light");
    await theme.init();
    expect(document.documentElement.dataset.theme).toBe("light");
    unmount(app);
    target.remove();
  });

  it("main.ts mounts through start() without awaiting IPC", () => {
    const main = readFileSync(resolve(__dirname, "../main.ts"), "utf8");
    expect(main).toMatch(/start\(target\)/);
    expect(main).not.toMatch(/await|\.then\(|\.finally\(/);
  });
});
