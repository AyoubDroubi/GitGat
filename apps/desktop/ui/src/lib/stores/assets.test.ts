import { beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "../api";
import {
  MOCK_ROOT,
  MOCK_TOOLS_ROOT,
  failMock,
  holdMock,
  mockAssetsCase,
  mockCalls,
  mockClean,
  resetMock,
} from "../mock";
import type { AssetRow } from "../types";
import { ASSET_PAGE, assets } from "./assets.svelte";
import { repo } from "./repo.svelte";

const pages = () => mockCalls.filter((c) => c.command === "assets_page");
const loads = () => mockCalls.filter((c) => c.command === "load_assets");
const at = (index: number): AssetRow | undefined => assets.rows.slice(index, index + 1)[0];
const pathAt = (index: number) => {
  const row = at(index);
  return row?.type === "asset" ? row.path : row?.level;
};

async function settled(check: () => void) {
  await vi.waitFor(check, { timeout: 3000 });
}

describe("assets store", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    mockCalls.length = 0;
  });

  it("holds one page of thousands of files", async () => {
    await assets.load();
    expect(assets.summary!.total).toBeGreaterThan(8_000);
    expect(assets.head!.matches).toBe(assets.summary!.total);
    // Level actors are folded, so there are fewer rows than files.
    expect(assets.rows.length).toBeLessThan(assets.summary!.total);
    expect(assets.rows.length).toBeGreaterThan(2_000);
    expect(pages()).toHaveLength(1);
    expect(at(0)).toBeDefined();
    expect(at(ASSET_PAGE)).toBeUndefined();
  });

  it("reads the page on screen once and keeps only the pages around it", async () => {
    await assets.load();
    for (let page = 1; page <= 12; page++) {
      assets.show(page * ASSET_PAGE, page * ASSET_PAGE + 10);
      assets.show(page * ASSET_PAGE + 1, page * ASSET_PAGE + 11);
      await settled(() => expect(at(page * ASSET_PAGE)).toBeDefined());
    }
    expect(pages()).toHaveLength(13);
    expect(at(0)).toBeUndefined();
    assets.show(0, 10);
    await settled(() => expect(at(0)).toBeDefined());
  });

  it("a reload that finds nothing new reads no rows again", async () => {
    await assets.load();
    await assets.load();
    expect(loads()).toHaveLength(2);
    expect(pages()).toHaveLength(1);
    mockClean();
    await assets.load();
    expect(pages()).toHaveLength(2);
    expect(assets.head!.facets!.changed).toBe(0);
  });

  it("calls during a load share one follow-up", async () => {
    const release = holdMock("load_assets");
    const first = assets.load();
    void assets.load();
    void assets.load();
    expect(assets.loading).toBe(true);
    release();
    await first;
    expect(loads()).toHaveLength(2);
    expect(assets.loading).toBe(false);
  });

  it("drops the answer for a repository that is no longer open", async () => {
    const release = holdMock("load_assets");
    const loading = assets.load();
    await repo.open(MOCK_TOOLS_ROOT);
    release();
    await loading;
    expect(assets.summary).toBeNull();
    expect(assets.error).toBeNull();
  });

  it("shows the newest filter when an older answer arrives late", async () => {
    await assets.load();
    const release = holdMock("assets_page");
    assets.filter({ kind: "sound" });
    // Only the first request waits for the hold.
    const newer = vi.spyOn(api, "assetsPage").mockImplementationOnce(async (_q, offset) => ({
      revision: assets.head!.revision,
      offset,
      totalRows: 1,
      matches: 1,
      rows: [{ type: "group", level: "newest", actors: { count: 1, changed: 0, expanded: false } }],
      facets: null,
    }));
    assets.filter({ kind: "mesh" });
    await settled(() => expect(pathAt(0)).toBe("newest"));
    release();
    newer.mockRestore();
    await new Promise((r) => setTimeout(r, 10));
    expect(pathAt(0)).toBe("newest");
  });

  it("a failed load leaves no list and says why; the next one recovers", async () => {
    await assets.load();
    failMock("load_assets", { kind: "attributes_overridden", message: "info/attributes overrides" });
    await assets.load();
    expect(assets.summary).toBeNull();
    expect(assets.rows.length).toBe(0);
    expect(assets.error).toEqual({ kind: "attributes_overridden", message: "info/attributes overrides" });
    await assets.load();
    expect(assets.error).toBeNull();
    expect(assets.rows.length).toBeGreaterThan(0);
  });

  it("keeps the list when only its rows can't be read, and can retry", async () => {
    await assets.load();
    failMock("assets_page", { kind: "internal", message: "worker stopped" });
    assets.filter({ kind: "sound" });
    await settled(() => expect(assets.pageError).toBe("Barrage Gate ran into an error of its own"));
    assets.retry();
    await settled(() => expect(assets.pageError).toBeNull());
    expect(assets.head!.matches).toBe(360);
  });

  it("reads the list again when the backend no longer has it", async () => {
    await assets.load();
    failMock("assets_page", { kind: "assets_not_loaded", message: "not listed yet" });
    assets.filter({ kind: "sound" });
    await settled(() => expect(loads()).toHaveLength(2));
    expect(assets.pageError).toBeNull();
  });

  it("opens and folds a level", async () => {
    await assets.load();
    assets.filter({ search: "L_HeroLevel" });
    await settled(() => expect(assets.rows.length).toBe(1));
    assets.toggle("Content/Maps/L_HeroLevel.umap");
    await settled(() => expect(assets.rows.length).toBe(641));
    expect(at(1)).toMatchObject({ kind: "levelActor", nested: true });
    assets.toggle("Content/Maps/L_HeroLevel.umap");
    await settled(() => expect(assets.rows.length).toBe(1));
  });

  it("another repository starts without the filters of the last one", async () => {
    await assets.load();
    assets.filter({ kind: "mesh", folder: "Content" });
    expect(assets.filtered).toBe(true);
    mockAssetsCase(null);
    await repo.open(MOCK_ROOT);
    expect(assets.filtered).toBe(false);
    expect(assets.summary).toBeNull();
  });
});
