import { describe, expect, it } from "vitest";
import { commitLabel, formatBytes, relativeTime, splitPath } from "./format";

describe("format", () => {
  it("formats byte sizes", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(formatBytes(50_436_096)).toBe("48.1 MB");
    expect(formatBytes(3 * 1024 ** 3)).toBe("3.0 GB");
  });

  it("splits a path into folder and name", () => {
    expect(splitPath("Docs/Levels/مستوى_الكهف.md")).toEqual({
      folder: "Docs/Levels/",
      name: "مستوى_الكهف.md",
    });
    expect(splitPath("README.md")).toEqual({ folder: "", name: "README.md" });
  });

  it("builds the commit label", () => {
    expect(commitLabel(1, "main")).toBe("Commit 1 file to main");
    expect(commitLabel(2, "feature/hero-level")).toBe("Commit 2 files to feature/hero-level");
    expect(commitLabel(0, "main")).toBe("Commit 0 files to main");
    expect(commitLabel(3, null)).toBe("Commit 3 files to detached HEAD");
  });

  it("relative times", () => {
    const now = 1_000_000;
    expect(relativeTime(now - 30, now)).toBe("just now");
    expect(relativeTime(now - 7200, now)).toBe("2h ago");
    expect(relativeTime(now - 3 * 86400, now)).toBe("3d ago");
  });
});
