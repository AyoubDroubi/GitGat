import { beforeEach, describe, expect, it, vi } from "vitest";
import { copyText, fullPath, unrealPath } from "./copy";
import { toasts } from "./stores/toast.svelte";

describe("copying", () => {
  const writeText = vi.fn(async (_: string) => {});
  beforeEach(() => {
    toasts.items.length = 0;
    writeText.mockReset();
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  });

  it("says what was copied", async () => {
    await copyText("abc", "Path copied");
    expect(writeText).toHaveBeenCalledWith("abc");
    expect(JSON.stringify(toasts.items)).toContain("Path copied");
  });

  it("says when it could not", async () => {
    writeText.mockRejectedValueOnce(new Error("no"));
    await copyText("abc", "Path copied");
    expect(JSON.stringify(toasts.items)).toContain("Could not copy to the clipboard");
    expect(JSON.stringify(toasts.items)).not.toContain("Path copied");
  });

  it("writes a full path as Windows does", () => {
    expect(fullPath("D:\\Projects\\Game", "Content/Maps/L_Hero.umap")).toBe("D:\\Projects\\Game\\Content\\Maps\\L_Hero.umap");
    expect(fullPath("D:\\", "a.txt")).toBe("D:\\a.txt");
    expect(fullPath("//server/share/Game", "a/b.txt")).toBe("\\\\server\\share\\Game\\a\\b.txt");
  });

  it("knows the name of an asset inside Unreal", () => {
    expect(unrealPath("Content/Maps/L_Hero.umap")).toBe("/Game/Maps/L_Hero");
    expect(unrealPath("Plugins/X/Content/Y.uasset")).toBe("/X/Y");
    expect(unrealPath("Plugins/Group/X/Content/A/Y.uasset")).toBe("/X/A/Y");
    // The project may be in a folder of its own.
    expect(unrealPath("Game/Content/Maps/L.umap")).toBe("/Game/Maps/L");
    expect(unrealPath("Work/Castle/Content/Old/Content/L.umap")).toBe("/Game/Old/Content/L");
    expect(unrealPath("Castle/Plugins/Group/X/Content/A/Y.uasset")).toBe("/X/A/Y");
    expect(unrealPath("Content/Plugins/Y.uasset")).toBe("/Game/Plugins/Y");
    expect(unrealPath("Castle/MyContent/Y.uasset")).toBeNull();
    expect(unrealPath("Content/Maps/readme.txt")).toBeNull();
    expect(unrealPath("Source/X.cpp")).toBeNull();
  });
});
