// The Assets list of the fixture backend: about 9,000 protected files of
// every kind, and the filtering `src-tauri/src/api/assets.rs` does in the app.

import type {
  AssetFacets,
  AssetFileRow,
  AssetKind,
  AssetQuery,
  AssetRow,
  AssetsPage,
  ChangeEntry,
  LevelActors,
  LocalChange,
  MockLock,
} from "./types";

export interface MockAsset {
  path: string;
  kind: AssetKind;
  size: number | null;
  level: string | null;
}

const MB = 1024 * 1024;
const OPEN_WORLD = "Content/Maps/World/L_OpenWorld.umap";
/** Its actors are protected, the level file itself is not. */
const ARENA = "Content/Maps/Test/L_Arena.umap";

/** The same numbers on every run. */
function random(seed: number): () => number {
  let x = seed;
  return () => {
    x = (x * 1103515245 + 12345) & 0x7fffffff;
    return x / 0x7fffffff;
  };
}

/** [kind, folder, prefix, extension, names, variants, typical MB] */
const SETS: [AssetKind, string, string, string, string[], number, number][] = [
  ["level", "Content/Maps/Levels", "L_", "umap", ["Canyon", "Cave", "Village", "Gate", "Harbor"], 6, 40],
  ["blueprint", "Content/Blueprints/Props", "BP_", "uasset", ["Door", "Lever", "Chest", "Torch", "Bridge", "Crate"], 50, 1.5],
  ["blueprint", "Content/Blueprints/AI", "BP_Enemy_", "uasset", ["Scout", "Guard", "Brute", "Shaman"], 20, 3],
  ["widget", "Content/UI", "WBP_", "uasset", ["Menu", "Inventory", "Map", "Dialog", "Hud"], 16, 0.4],
  ["material", "Content/Materials", "M_", "uasset", ["Rock", "Sand", "Wood", "Metal", "Cloth", "Glass"], 40, 0.7],
  ["texture", "Content/Textures/Environment", "T_", "uasset", ["Cliff", "Ground", "Bark", "Plaster", "Tiles"], 260, 22],
  ["texture", "Art/Source/Textures", "", "psd", ["cliff", "banner", "crest"], 30, 180],
  ["mesh", "Content/Meshes/Environment", "SM_", "uasset", ["Rock", "Pillar", "Wall", "Arch", "Cart", "Fence"], 200, 9],
  ["mesh", "Art/Source/Meshes", "", "fbx", ["arch", "gate", "tower"], 40, 34],
  ["animation", "Content/Characters/Hero/Animations", "A_Hero_", "uasset", ["Run", "Jump", "Climb", "Attack", "Dodge"], 50, 2],
  ["effect", "Content/Effects", "NS_", "uasset", ["Dust", "Sparks", "Fire", "Rain"], 30, 1],
  ["sound", "Content/Audio", "S_", "uasset", ["Wind", "Steps", "Sword", "Crowd"], 90, 5],
  ["data", "Content/Data", "DA_", "uasset", ["Weapon", "Quest", "Loot"], 40, 0.05],
  ["asset", "Content/Characters/Hero", "Hero", "uasset", ["Physics", "Rig", "Skeleton"], 8, 1],
  ["file", "Build/Movies", "", "mp4", ["intro", "credits"], 4, 300],
];

function kindOf(path: string): AssetKind {
  const name = path.split("/").pop() ?? path;
  if (name.endsWith(".umap")) return "level";
  if (name.startsWith("BP_")) return "blueprint";
  return name.startsWith("M_") ? "material" : "asset";
}

function actors(level: string, count: number, next: () => number): MockAsset[] {
  const below = level.replace(/^Content\//, "").replace(/\.umap$/, "");
  const letters = "0123456789ABCDEFGHJKLMNPQRSTUVWXYZ";
  const code = (n: number) => Array.from({ length: n }, () => letters[Math.floor(next() * letters.length)]).join("");
  return Array.from({ length: count }, () => ({
    path: `Content/__ExternalActors__/${below}/${code(1)}/${code(2)}/${code(22)}.uasset`,
    kind: "levelActor" as const,
    size: 4_000 + Math.floor(next() * 60_000),
    level,
  }));
}

function build(known: string[]): MockAsset[] {
  const next = random(7);
  const size = (mb: number) => Math.round(mb * MB * (0.3 + next() * 1.6));
  const out: MockAsset[] = known.map((path) => ({
    path,
    kind: kindOf(path),
    size: size(path.endsWith(".umap") ? 48 : 2),
    level: null,
  }));
  for (const [kind, folder, prefix, ext, names, variants, mb] of SETS) {
    for (const name of names) {
      for (let i = 1; i <= variants; i++) {
        const path = `${folder}/${name}/${prefix}${name}_${String(i).padStart(2, "0")}.${ext}`;
        // A few blobs a partial clone does not have.
        out.push({ path, kind, size: kind === "texture" && i % 97 === 0 ? null : size(mb), level: null });
      }
    }
  }
  out.push({ path: OPEN_WORLD, kind: "level", size: size(30), level: null });
  out.push({ path: "Content/Characters/Hero/بطل_القصة.uasset", kind: "asset", size: size(1), level: null });
  out.push({
    path: "Content/Environment/Kits/Canyon/Modular/Cliffs/Variants/SM_Canyon_Cliff_Overhang_Weathered_Large_Corner_Left_02.uasset",
    kind: "mesh",
    size: size(20),
    level: null,
  });
  out.push(...actors(OPEN_WORLD, 4_200, next));
  out.push(...actors("Content/Maps/L_HeroLevel.umap", 640, next));
  out.push(...actors(ARENA, 75, next));
  for (const name of ["Moved", "Orphan"]) {
    out.push({ path: `Content/__ExternalActors__/${name}.uasset`, kind: "levelActor", size: 9_000, level: null });
  }
  return out;
}

let built: MockAsset[] | null = null;

/** Protected files of the fixture game, with `known` among them, sorted. */
export function mockAssets(known: string[]): MockAsset[] {
  built ??= sorted(build(known));
  return built;
}

function sorted(list: MockAsset[]): MockAsset[] {
  return list
    .map((a) => ({ a, key: a.path.toLowerCase() }))
    .sort((x, y) => (x.key < y.key ? -1 : x.key > y.key ? 1 : 0))
    .map((x) => x.a);
}

/** The state behind one answer. */
export interface MockAssetList {
  revision: number;
  onBranch: MockAsset[];
  entries: ChangeEntry[];
  locks: MockLock[] | null;
}

/** The list with the new files of the working tree in it. */
export function withNewFiles(list: MockAssetList): { file: MockAsset; isNew: boolean }[] {
  const known = new Set(list.onBranch.map((a) => a.path));
  const added = list.entries
    .filter((e) => e.lockable && !known.has(e.path) && e.unstaged !== "D")
    .map((e) => ({ path: e.path, kind: kindOf(e.path), size: 1_887_436, level: null }));
  const fresh = new Set(added.map((a) => a.path));
  const all = added.length ? sorted([...list.onBranch, ...added]) : list.onBranch;
  return all.map((file) => ({ file, isNew: fresh.has(file.path) }));
}

function changeOf(e: ChangeEntry | undefined): LocalChange | null {
  if (!e) return null;
  return {
    status: e.conflicted ? "U" : (e.unstaged ?? e.staged ?? "M"),
    staged: e.staged !== null,
    unstaged: e.unstaged !== null || e.conflicted,
  };
}

export function mockAssetsPage(
  list: MockAssetList,
  query: AssetQuery,
  offset: number,
  limit: number,
  wantFacets: boolean,
): AssetsPage {
  const search = query.search.trim().replaceAll("\\", "/").toLowerCase();
  const folder = query.folder.replace(/^\/+|\/+$/g, "");
  const inFolder = folder ? `${folder.toLowerCase()}/` : "";
  const depth = folder ? folder.split("/").length : 0;
  const entries = new Map(list.entries.map((e) => [e.path, e]));
  const locks = new Map((list.locks ?? []).map((l) => [l.path, l]));
  const open = new Set(query.expanded.map((l) => l.toLowerCase()));

  const kinds: AssetFacets["kinds"] = {};
  const lockCounts = { mine: 0, theirs: 0, free: 0 };
  const folders = new Map<string, number>();
  let changedCount = 0;
  let matches = 0;
  const files: AssetFileRow[] = [];
  const groups = new Map<string, { level: string | null; rows: AssetFileRow[]; actors: LevelActors }>();

  for (const { file, isNew } of withNewFiles(list)) {
    const place = file.level ?? file.path;
    const found = !search || file.path.toLowerCase().includes(search) || place.toLowerCase().includes(search);
    if (!found || !place.toLowerCase().startsWith(inFolder)) continue;
    const change = changeOf(entries.get(file.path));
    const lock = locks.get(file.path);
    const held = lock ? (lock.owner === null ? "mine" : "theirs") : "free";
    const ofKind = !query.kind || query.kind === file.kind;
    const ofLock = !query.lock || query.lock === "all" || query.lock === held;
    if (ofKind && ofLock && change) changedCount++;
    if (query.changed && !change) continue;
    if (ofKind) lockCounts[held]++;
    if (!ofLock) continue;
    kinds[file.kind] = (kinds[file.kind] ?? 0) + 1;
    if (!ofKind) continue;
    matches++;
    const parts = place.split("/");
    if (parts.length > depth + 1) folders.set(parts[depth], (folders.get(parts[depth]) ?? 0) + 1);
    const row: AssetFileRow = {
      type: "asset",
      path: file.path,
      kind: file.kind,
      size: file.size,
      isNew,
      change,
      nested: file.kind === "levelActor",
      actors: null,
      ...(lock ? { lock } : {}),
    };
    if (file.kind !== "levelActor") {
      files.push(row);
      continue;
    }
    const key = file.level?.toLowerCase() ?? "";
    let group = groups.get(key);
    if (!group) {
      group = { level: file.level, rows: [], actors: { count: 0, changed: 0, expanded: open.has(key) } };
      groups.set(key, group);
    }
    group.rows.push(row);
    group.actors.count++;
    if (change) group.actors.changed++;
  }

  const blocks: { key: string; rows: AssetRow[] }[] = files.map((row) => {
    const key = row.path.toLowerCase();
    const group = groups.get(key);
    if (!group) return { key, rows: [row] };
    groups.delete(key);
    return { key, rows: [{ ...row, actors: group.actors }, ...(group.actors.expanded ? group.rows : [])] };
  });
  for (const [key, g] of groups) {
    const head: AssetRow = { type: "group", level: g.level, actors: g.actors };
    // "" (level not known) goes last.
    blocks.push({ key: key || "\uffff", rows: [head, ...(g.actors.expanded ? g.rows : [])] });
  }
  if (groups.size) blocks.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
  if (query.sort !== "path") {
    const value = (row: AssetRow): string | number => {
      if (row.type === "group") return query.sort === "name" ? (row.level ?? "").replace(/^.*\//, "").toLowerCase() : "";
      if (query.sort === "name") return row.path.replace(/^.*\//, "").toLowerCase();
      if (query.sort === "size") return row.size ?? -1;
      return query.sort === "kind" ? row.kind : (row.change?.status ?? "~");
    };
    const turn = query.descending ? -1 : 1;
    blocks.sort((a, b) => (value(a.rows[0]) < value(b.rows[0]) ? -turn : value(a.rows[0]) > value(b.rows[0]) ? turn : 0));
  }
  const rows = blocks.flatMap((b) => b.rows);

  const names = [...folders].map(([name, count]) => ({ name, count }));
  names.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
  return {
    revision: list.revision,
    offset,
    totalRows: rows.length,
    matches,
    rows: structuredClone(rows.slice(offset, offset + Math.min(limit, 500))),
    facets: wantFacets
      ? {
          kinds,
          changed: changedCount,
          folders: names.slice(0, 200),
          folderTotal: names.length,
          ...(list.locks ? { locks: lockCounts } : {}),
        }
      : null,
  };
}
