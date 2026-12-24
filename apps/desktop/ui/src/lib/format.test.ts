import { describe, expect, it } from "vitest";
import { commitLabel, formatBytes, relativeTime, remoteHost, shortLocation, splitPath } from "./format";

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
    expect(commitLabel(3, null)).toBe("Commit 3 files to no branch");
  });

  it("relative times", () => {
    const now = 1_000_000;
    expect(relativeTime(now - 30, now)).toBe("just now");
    expect(relativeTime(now - 7200, now)).toBe("2h ago");
    expect(relativeTime(now - 3 * 86400, now)).toBe("3d ago");
  });
});

describe("historyDate", () => {
  const now = new Date(2026, 11, 23, 12, 0).getTime() / 1000;
  it("is relative today, Yesterday, then a short date", async () => {
    const { historyDate } = await import("./format");
    expect(historyDate(now - 30 * 60, now)).toBe("30m ago");
    expect(historyDate(now - 3 * 3600, now)).toBe("3h ago");
    expect(historyDate(now - 20 * 3600, now)).toBe("Yesterday");
    expect(historyDate(new Date(2026, 11, 20, 9).getTime() / 1000, now)).toBe("Dec 20");
    expect(historyDate(new Date(2025, 11, 20, 9).getTime() / 1000, now)).toBe("Dec 20, 2025");
  });
});

describe("where a repository comes from, for the sidebar", () => {
  it.each([
    ["https://dev.azure.com/shafaq/Game/_git/Game", "dev.azure.com · shafaq"],
    ["git@github.com:shafaq/game.git", "github.com · shafaq"],
    ["github.com:shafaq/game.git", "github.com · shafaq"],
    ["ssh://git@github.com:22/shafaq/game.git", "github.com:22 · shafaq"],
    ["D:/Trials/remote.git", null],
    ["D:\\Trials\\remote.git", null],
    ["file:///D:/Trials/remote.git", null],
    ["../remote.git", null],
    ["\\\\nas\\git\\game.git", null],
    ["/srv/git/game.git", null],
    [null, null],
  ])("the host of %s", (remote, shown) => expect(remoteHost(remote)).toBe(shown));

  it.each([
    ["D:\\00_Ai\\Trials\\July\\game", "D:\\…\\July"],
    ["D:\\Work\\Games\\game", "D:\\Work\\Games"],
    ["D:\\game", "D:\\"],
    ["D:/a/b/c/game", "D:/…/c"],
    ["\\\\nas\\share\\a\\b\\game", "\\\\nas\\…\\b"],
    ["/home/sara/work/games/game", "/…/games"],
  ])("the folder of %s", (root, shown) => expect(shortLocation(root)).toBe(shown));
});
