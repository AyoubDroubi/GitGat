// In-memory fixture backend used outside Tauri (browser preview, vitest).
// Data = the design canvas: ShafaqGame on feature/hero-level, 2 ahead, the
// 7 changes, Sara's lock as the "theirs" example (mock-only `lockOwner`).
// Rejections are plain `{kind, message}` objects, as Tauri delivers them.

import { mockAssets, mockAssetsPage, withNewFiles } from "./mock-assets";
import { isLeftOver, isRestorable } from "./messages";
import { drafts } from "./stores/drafts.svelte";
import type { MockAsset, MockAssetList } from "./mock-assets";
import type {
  CompareCheck,
  Engine,
  Elsewhere,
  PictureView,
  FoundCommit,
  SearchPage,
  DiscardResult,
  PullResult,
  CombineView,
  AssetQuery,
  AssetsPage,
  AssetsSummary,
  BranchView,
  ChangeEntry,
  CommitFile,
  CommitWarning,
  Unprotected,
  IgnoredFiles,
  RuleCheck,
  Startable,
  RemovedRecent,
  Repair,
  CommitFiles,
  DiffLine,
  FileDiff,
  HeadView,
  HistoryPage,
  HistoryRow,
  LeftOut,
  AffectedFile,
  Unfinished,
  LockabilityState,
  LockRules,
  RefLabel,
  RemoteBranchView,
  RecentEntry,
  RepoFileId,
  Suspect,
  RepoSummary,
  StatusView,
  ToolVersions,
  SuggestOptions,
  CommitHelp,
  TypedMessage,
  MergeVersions,
  Merging,
  Kept,
  KeptCommit,
  MergedBranch,
  Tag,
  Ignored,
  RevertView,
} from "./types";
import { licenceOf, gameFiles, previewOf, suggest, toolsFiles, viewOf, why, type MockFiles } from "./mock-files";

export const MOCK_ROOT = "D:\\Projects\\ShafaqGame";
export const MOCK_TOOLS_ROOT = "D:\\Projects\\ShafaqTools";
const MISSING_ROOT = "E:\\Archive\\PrototypeVR";

interface MockRepo {
  summary: Omit<RepoSummary, "generation" | "watching" | "warnings">;
  entries: ChangeEntry[];
  lockability: LockabilityState;
  branches: BranchView[];
  remotes: RemoteBranchView[];
  /** Topological, newest first; `graph` is recomputed per page. */
  history: HistoryRow[];
  /** Branch and tag labels by commit id. */
  refs: Map<string, StoredRef[]>;
  /** Files of commits made in the preview (others are generated). */
  commitFiles: Map<string, CommitFile[]>;
  /** `lock_rules` answer, or the error it fails with. */
  lockRules: LockRules | { kind: string; message: string };
  /** Protected files of the default branch. */
  assets: MockAsset[];
  /** The commits made on a detached HEAD are on no branch yet. */
  loose?: boolean;
  /** Branches that `update_from` brought in. */
  updated?: Set<string>;
  /** What a switch or pull that did not finish left. */
  unfinished?: Unfinished;
  /** The Repository files screen; made when it is first asked for. */
  files?: MockFiles;
}

interface MockState {
  repos: Map<string, MockRepo>;
  recents: RecentEntry[];
  current: MockRepo | null;
  generation: number;
  /** `get_setting` / `set_setting` store. */
  settings: Map<string, string>;
  /** `typed_message` / `keep_message` store, by root. */
  messages: Map<string, TypedMessage>;
  tools: ToolVersions;
}

function entry(
  path: string,
  staged: ChangeEntry["staged"],
  unstaged: ChangeEntry["unstaged"],
  lockable: boolean,
  extra: Partial<ChangeEntry> = {},
): ChangeEntry {
  return {
    path,
    staged,
    unstaged,
    conflicted: false,
    renamedFrom: null,
    lockable,
    headOid: unstaged === "?" || staged === "A" ? null : mockOid(),
    indexOid: unstaged === "?" ? null : mockOid(),
    worktreeStamp: unstaged === "D" ? null : mockStamp(),
    level: levelOf(path),
    ...extra,
  };
}

/** Mirrors `level_of` in Rust, for the paths of the fixture. */
function levelOf(path: string): string | null {
  if (path.endsWith(".umap")) return path;
  const actor = /^(.*)\/__ExternalActors__\/(.+)\/[^/]\/[^/]{2}\/[^/]+\.uasset$/.exec(path);
  return actor ? `${actor[1]}/${actor[2]}.umap` : null;
}

let oidCounter = 0;
let stampCounter = 0;
const mockOid = () => (++oidCounter).toString(16).padStart(40, "0");
const mockStamp = () => `${1_700_000_000_000_000_000 + ++stampCounter}:${100 + stampCounter}`;

const HOUR = 3600;

function hex(seed: number): string {
  let out = "";
  let x = seed * 2654435761;
  while (out.length < 40) {
    x = (x * 1103515245 + 12345) >>> 0;
    out += x.toString(16).padStart(8, "0");
  }
  return out.slice(0, 40);
}

/**
 * TypeScript port of `barrage_core::graph::layout` (mock only): the lane of
 * every row from the topological list, so the fixture graph matches what Rust
 * would send.
 */
function layoutRows(rows: HistoryRow[]): void {
  const lanes: (string | null)[] = [];
  const free = (skip: number | null): number => {
    const i = lanes.findIndex((l, n) => l === null && n !== skip);
    if (i >= 0) return i;
    lanes.push(null);
    return lanes.length - 1;
  };
  for (const row of rows) {
    let column = lanes.indexOf(row.id);
    if (column < 0) column = free(null);
    for (let i = 0; i < lanes.length; i++) if (i !== column && lanes[i] === row.id) lanes[i] = null;
    lanes[column] = row.parents[0] ?? null;
    for (const parent of row.parents.slice(1)) {
      let col = lanes.indexOf(parent);
      if (col < 0) col = free(column);
      lanes[col] = parent;
    }
    const parentColumns = row.parents.map((p) => lanes.indexOf(p)).filter((i) => i >= 0);
    while (lanes.length > 0 && lanes[lanes.length - 1] === null) lanes.pop();
    row.graph = { column, parentColumns, width: Math.max(lanes.length, column + 1) };
  }
}

/** Mock refs are stored as local/remote/tag; the head branch is `head` per page. */
type StoredRef = { name: string; kind: "local" | "remote" | "tag" };

const AUTHORS = ["Ayoub Aldroubi", "Sara Haddad", "Omar Saleh", "Lina Odeh"];
const TAIL_SUBJECTS = [
  "feat(level): lighting pass on the canyon",
  "fix(ai): archers ignore downed players",
  "chore(build): bump cook cache size",
  "feat(audio): wind ambience for the gate",
  "fix(ui): health bar overlaps subtitles",
  "docs: blueprint naming",
  "feat(materials): wet rock variant",
  "chore(config): scalability presets",
];

/**
 * The design canvas's History artboard (three lanes: hero-level, the Archer
 * AI merge, a release branch), then a generated tail with a short feature
 * branch every ten commits, 1,284 commits in total, so paging and the
 * multi-lane graph can be seen in the preview.
 */
function historyRows(now: number, total = 1284): { history: HistoryRow[]; refs: Map<string, StoredRef[]> } {
  type Raw = [summary: string, author: string, hoursAgo: number, parents: number[], refs: StoredRef[]];
  const head: Raw[] = [
    ["feat(level): hero door and lighting pass", AUTHORS[0], 3, [2], [{ name: "feature/hero-level", kind: "local" }]],
    ["Merge PR 142: Archer AI patrol routes", AUTHORS[0], 2.5, [4, 3], [{ name: "origin/main", kind: "remote" }]],
    ["fix(level): door collision on stairs", AUTHORS[0], 5, [4], []],
    ["feat(ai): archer keeps distance from player", AUTHORS[1], 26, [6], [
      { name: "origin/feature/archer-ai", kind: "remote" },
    ]],
    ["chore(level): block out hero arena", AUTHORS[0], 28, [5], [
      { name: "main", kind: "local" },
      { name: "origin/feature/hero-level", kind: "remote" },
    ]],
    ["release: vertical slice 0.3", AUTHORS[2], 72, [7], [
      { name: "origin/release/0.3", kind: "remote" },
      { name: "v0.3.0", kind: "tag" },
    ]],
    ["feat(ai): archer patrol spline", AUTHORS[1], 74, [7], []],
    ["fix(build): cook settings for Windows", AUTHORS[2], 96, [8], [{ name: "fix/stairs-collision", kind: "local" }]],
    ["docs: level naming rules", AUTHORS[0], 120, [9], [{ name: "spike/lumen-settings", kind: "local" }]],
    ["chore: protect *.uasset and *.umap as lockable", AUTHORS[0], 122, [10], []],
  ];
  const raw: Raw[] = head.slice(0, total);
  for (let i = raw.length; i < total; i++) {
    const last = i === total - 1;
    // Every tenth commit merges a two-commit feature branch.
    const k = i % 10;
    const parents = last ? [] : k === 0 && i + 3 < total ? [i + 3, i + 1] : [i + 1];
    const summary = k === 0 ? `Merge PR ${140 - Math.floor(i / 10)}: ${TAIL_SUBJECTS[(i / 10) % 8 | 0]}` : TAIL_SUBJECTS[i % 8];
    raw.push([summary, AUTHORS[i % 4], 122 + (i - 9) * 7, parents, []]);
  }
  const ids = raw.map((_, i) => hex(i + 1));
  const refs = new Map<string, StoredRef[]>();
  const rows = raw.map(([summary, authorName, hoursAgo, parents, r], i) => {
    if (r.length) refs.set(ids[i], r);
    return {
      id: ids[i],
      shortId: ids[i].slice(0, 7),
      parents: parents.filter((p) => p < raw.length).map((p) => ids[p]),
      summary,
      authorName,
      time: Math.round(now - hoursAgo * HOUR),
      refs: [],
      graph: { column: 0, parentColumns: [], width: 1 },
    } satisfies HistoryRow;
  });
  layoutRows(rows);
  return { history: rows, refs };
}

/** Remote-tracking branches from the stored labels, sorted by name. */
function remotesOf(r: MockRepo): RemoteBranchView[] {
  const out: RemoteBranchView[] = [];
  for (const row of r.history) {
    for (const ref of r.refs.get(row.id) ?? []) {
      if (ref.kind !== "remote") continue;
      out.push({ name: ref.name, target: row.id, summary: row.summary, authorName: row.authorName, time: row.time });
    }
  }
  return out.sort((a, b) => a.name.localeCompare(b.name));
}

/** Commit a ref name points at (branch, remote branch or tag). */
function tipOf(r: MockRepo, name: string): string | undefined {
  for (const [id, refs] of r.refs) if (refs.some((x) => x.name === name)) return id;
  return undefined;
}

function addLabel(r: MockRepo, id: string, label: StoredRef): void {
  r.refs.set(id, [...(r.refs.get(id) ?? []), label]);
}

function removeLabel(r: MockRepo, name: string, kind: StoredRef["kind"]): void {
  for (const [id, refs] of r.refs) r.refs.set(id, refs.filter((x) => !(x.name === name && x.kind === kind)));
}

const KIND_ORDER = { head: 0, local: 1, remote: 2, tag: 3 } as const;

function branch(
  name: string,
  upstream: string | null,
  ahead: number,
  behind: number,
  isHead: boolean,
): BranchView {
  return { name, upstream, ahead, behind, isHead, gone: false, tipSummary: null };
}

/** The Archer AI merge of the History artboard ("FILES · 6"). */
const MERGE_FILES: CommitFile[] = [
  { path: "Content/Blueprints/AI/BP_Enemy_Archer.uasset", status: "M", renamedFrom: null },
  { path: "Content/AI/BT_ArcherPatrol.uasset", status: "A", renamedFrom: null },
  { path: "Content/AI/BB_Archer.uasset", status: "A", renamedFrom: null },
  { path: "Content/Maps/L_Forest.umap", status: "M", renamedFrom: null },
  { path: "Source/Shafaq/ArcherAIController.cpp", status: "M", renamedFrom: null },
  { path: "Source/Shafaq/ArcherAIController.h", status: "M", renamedFrom: null },
];

const FILE_POOL = [
  "Content/Maps/L_HeroLevel.umap",
  "Config/DefaultEngine.ini",
  "Source/Shafaq/HeroDoor.cpp",
  "Docs/Levels/مستوى_الكهف.md",
  "Content/Materials/M_Stone.uasset",
  "Source/Shafaq/HeroDoor.h",
  "Content/Blueprints/BP_HeroDoor.uasset",
];

function foundCommit(c: HistoryRow, path: string | null): FoundCommit {
  const { id, shortId, parents, summary, authorName, time } = c;
  return { id, shortId, parents: [...parents], summary, authorName, time, path };
}

/** Files of a fixture commit: stored, the artboard's merge, or generated. */
function filesOf(r: MockRepo, id: string): CommitFile[] {
  const stored = r.commitFiles.get(id);
  if (stored) return stored;
  const at = r.history.findIndex((x) => x.id === id);
  if (at < 0) fail("process", `bad object ${id}`);
  const row = r.history[at];
  if (row.summary.startsWith("Merge PR 142")) return MERGE_FILES;
  const root = row.parents.length === 0;
  const n = 1 + (at % 3);
  return Array.from({ length: n }, (_, k) => ({
    path: FILE_POOL[(at + k * 3) % FILE_POOL.length],
    status: root ? "A" : k === 1 && at % 5 === 0 ? "A" : "M",
    renamedFrom: null,
  }));
}

function commitDiff(path: string, status: CommitFile["status"], seed: number): FileDiff["kind"] {
  if (/\.(uasset|umap)$/.test(path)) {
    const size = 400_000 + (seed % 97) * 13_337;
    return { type: "binary", oldSize: status === "A" ? null : size - 4_096, newSize: size, isLfs: true };
  }
  const name = path.split("/").pop() ?? path;
  const lines: FileDiff["kind"] = {
    type: "text",
    truncated: false,
    hunks: [
      {
        header: "@@ -10,4 +10,5 @@",
        oldStart: 10,
        newStart: 10,
        lines: [
          { kind: "context", oldNo: 10, newNo: 10, text: `// ${name}` },
          { kind: "deleted", oldNo: 11, newNo: null, text: "PatrolRadius = 600.f;" },
          { kind: "added", oldNo: null, newNo: 11, text: "PatrolRadius = 900.f;" },
          { kind: "added", oldNo: null, newNo: 12, text: "KeepDistance = 450.f;" },
          { kind: "context", oldNo: 12, newNo: 13, text: "bAutoActivate = true;" },
        ],
      },
    ],
  };
  return lines;
}

function fixture(): MockState {
  const now = Math.floor(Date.now() / 1000);
  const game: MockRepo = {
    summary: {
      root: MOCK_ROOT,
      name: "ShafaqGame",
      branch: "feature/hero-level",
      detachedAt: null,
      remote: "https://dev.azure.com/shafaq/ShafaqGame/_git/ShafaqGame",
      defaultBranch: "origin/main",
    },
    entries: [
      entry("Content/Maps/L_HeroLevel.umap", "M", null, true),
      entry("Content/Blueprints/BP_HeroDoor.uasset", "A", null, true),
      entry("Config/DefaultEngine.ini", null, "M", false),
      entry("Content/Materials/M_Stone.uasset", null, "M", true),
      entry("Content/Blueprints/AI/BP_Enemy_Archer.uasset", null, "M", true, {
        lockOwner: { name: "Sara Haddad", age: "2h" },
      }),
      entry("Docs/OldIntro.txt", null, "D", false),
      entry("Docs/Levels/مستوى_الكهف.md", null, "?", false),
    ],
    lockability: { state: "ok" },
    branches: [
      branch("feature/hero-level", "origin/feature/hero-level", 2, 0, true),
      // Merged on the remote and deleted there: the upstream is gone.
      { ...branch("fix/stairs-collision", "origin/fix/stairs-collision", 0, 0, false), gone: true },
      branch("main", "origin/main", 0, 2, false),
      branch("spike/lumen-settings", null, 0, 0, false),
    ],
    commitFiles: new Map(),
    remotes: [],
    assets: mockAssets([
      "Content/Maps/L_HeroLevel.umap",
      "Content/Maps/L_Forest.umap",
      "Content/Materials/M_Stone.uasset",
      "Content/Materials/M_Water.uasset",
      "Content/Blueprints/AI/BP_Enemy_Archer.uasset",
    ]),
    // The lock design: two of yours, two of Sara's, one stale of Omar's.
    lockRules: {
      patterns: ["*.uasset", "*.umap", "Art/Source/**", "*.mp4"],
      source: "origin/main",
      nested: [],
      mockLocks: [
        { path: "Content/Maps/L_HeroLevel.umap", owner: null, age: "3h", stale: false },
        { path: "Content/Blueprints/BP_HeroDoor.uasset", owner: null, age: "3h", stale: false, newFile: true },
        { path: "Content/Blueprints/AI/BP_Enemy_Archer.uasset", owner: "Sara Haddad", age: "2h", stale: false },
        { path: "Content/Maps/L_Forest.umap", owner: "Sara Haddad", age: "1 day", stale: false },
        { path: "Content/Materials/M_Water.uasset", owner: "Omar Saleh", age: "9 days", stale: true },
      ],
    },
    ...historyRows(now),
  };
  const tools: MockRepo = {
    summary: {
      root: MOCK_TOOLS_ROOT,
      name: "ShafaqTools",
      branch: "main",
      detachedAt: null,
      remote: "https://dev.azure.com/shafaq/ShafaqTools/_git/ShafaqTools",
      defaultBranch: null,
    },
    entries: [entry("README.md", null, "M", false)],
    lockability: {
      state: "unavailable",
      kind: "no_default_branch",
      message: "origin/HEAD is not set, so the default branch is unknown",
    },
    branches: [branch("main", null, 0, 0, true)],
    commitFiles: new Map(),
    remotes: [],
    lockRules: { kind: "no_default_branch", message: "origin/HEAD is not set, so the default branch is unknown" },
    assets: [],
    ...historyRows(now, 4),
  };
  tools.refs = new Map([[tools.history[0].id, [{ name: "main", kind: "local" }]]]);
  for (const r of [game, tools]) r.remotes = remotesOf(r);
  return {
    repos: new Map([
      [MOCK_ROOT, game],
      [MOCK_TOOLS_ROOT, tools],
    ]),
    recents: [
      { path: MOCK_ROOT, name: "ShafaqGame", lastOpened: now - 2 * HOUR, exists: true },
      { path: MOCK_TOOLS_ROOT, name: "ShafaqTools", lastOpened: now - 30 * HOUR, exists: true },
      { path: MISSING_ROOT, name: "PrototypeVR", lastOpened: now - 400 * HOUR, exists: false },
    ],
    current: null,
    generation: 0,
    settings: new Map(),
    messages: new Map(),
    tools: { git: "2.47.1.windows.1", gitLfs: "3.5.1" },
  };
}

/** Settings the backend accepts, with their values (`settings.rs`). */
const ALLOWED_SETTINGS: Record<string, readonly string[]> = { theme: ["dark", "light"] };

function settingKey(args: Record<string, unknown>): string {
  const key = str(args, "key");
  if (!(key in ALLOWED_SETTINGS)) fail("invalid_input", `unknown setting \`${key}\``);
  return key;
}

let state: MockState = fixture();
/** What was discarded, for Undo. */
const thrownAway = new Map<string, ChangeEntry[]>();
/** What `ignore` wrote → the new files that it took out of the list. */
const ignored = new Map<string, ChangeEntry[]>();
let discards = 0;

/** Restores the fixture (tests). */
export function resetMock(): void {
  drafts.clear();
  helpByRoot = {};
  thrownAway.clear();
  ignored.clear();
  state = fixture();
  mockCalls.length = 0;
  holds.clear();
  answers.clear();
  failures.clear();
  assetsCase = null;
  gitCase = null;
  warned = [];
  unprotectedTypes = [];
  ignoredList = NOTHING_IGNORED;
  ruleCheck = NO_FAULTS;
  projectsWithoutGit.clear();
  noIgnore = null;
  notArrived = notOnServer = [];
  merging = null;
  lastCommit = null;
  assetsLoaded = null;
  networks.clear();
  pictures.clear();
  elsewhere = [];
  comparison = COMPARISON;
  engines = ENGINES;
  editorOpen = false;
}

const COMPARISON: CompareCheck = { engine: "5.7.4", download: null };
const ENGINES: Engine[] = [{ version: "5.7.4", folder: "D:\\UE_5.7", added: false }];
let comparison = COMPARISON;
let engines = ENGINES;
let editorOpen = false;
/** What `compare_check` answers (tests). */
export function mockCompare(check: CompareCheck): void {
  comparison = check;
}
/** The engines of this computer (tests). */
export function mockEngines(list: Engine[]): void {
  engines = list;
}

let elsewhere: Elsewhere[] = [];
/** What `changed_elsewhere` answers (tests). */
export function mockElsewhere(files: Elsewhere[]): void {
  elsewhere = files;
}

/** A grey square. */
export const MOCK_PICTURE = "data:image/gif;base64,R0lGODlhAQABAIAAAICAgAAAACwAAAAAAQABAAACAkQBADs=";
const pictures = new Map<string, PictureView>();
/** What `read_picture` says about `path` at `at` (tests). */
export function mockPicture(at: string, path: string, picture: PictureView): void {
  pictures.set(`${at}:${path}`, picture);
}

const DIFFS: Record<string, FileDiff["kind"]> = {
  "Content/Maps/L_HeroLevel.umap": { type: "binary", oldSize: 50_436_096, newSize: 50_960_384, isLfs: true },
  "Content/Blueprints/BP_HeroDoor.uasset": { type: "binary", oldSize: null, newSize: 1_887_436, isLfs: true },
  "Content/Materials/M_Stone.uasset": { type: "binary", oldSize: 734_003, newSize: 741_376, isLfs: true },
  "Content/Blueprints/AI/BP_Enemy_Archer.uasset": {
    type: "binary",
    oldSize: 3_250_585,
    newSize: 3_311_002,
    isLfs: true,
  },
  "Config/DefaultEngine.ini": {
    type: "text",
    truncated: false,
    hunks: [
      {
        header: "@@ -12,7 +12,9 @@ [/Script/Engine.RendererSettings]",
        oldStart: 12,
        newStart: 12,
        lines: [
          { kind: "context", oldNo: 12, newNo: 12, text: "r.DefaultFeature.AutoExposure=False" },
          { kind: "context", oldNo: 13, newNo: 13, text: "r.Mobile.EnableStaticAndCSMShadowReceivers=True" },
          { kind: "deleted", oldNo: 14, newNo: null, text: "r.Lumen.HardwareRayTracing=False" },
          { kind: "added", oldNo: null, newNo: 14, text: "r.Lumen.HardwareRayTracing=True" },
          { kind: "added", oldNo: null, newNo: 15, text: "r.Lumen.TraceMeshSDFs=1" },
          { kind: "added", oldNo: null, newNo: 16, text: "r.Shadow.Virtual.Enable=1" },
          { kind: "context", oldNo: 15, newNo: 17, text: "r.GenerateMeshDistanceFields=True" },
          { kind: "context", oldNo: 16, newNo: 18, text: "r.DynamicGlobalIlluminationMethod=1" },
          { kind: "context", oldNo: 17, newNo: 19, text: "r.ReflectionMethod=1" },
        ],
      },
    ],
  },
  "Docs/OldIntro.txt": {
    type: "text",
    truncated: false,
    hunks: [
      {
        header: "@@ -1,4 +0,0 @@",
        oldStart: 1,
        newStart: 0,
        lines: [
          { kind: "deleted", oldNo: 1, newNo: null, text: "Shafaq: intro sequence (draft)" },
          { kind: "deleted", oldNo: 2, newNo: null, text: "" },
          { kind: "deleted", oldNo: 3, newNo: null, text: "Fade in on the canyon, hero walks to the gate." },
          { kind: "deleted", oldNo: 4, newNo: null, text: "Replaced by the in-engine cinematic." },
        ],
      },
    ],
  },
  "Docs/Levels/مستوى_الكهف.md": {
    type: "text",
    truncated: false,
    hunks: [
      {
        header: "@@ -0,0 +1,5 @@",
        oldStart: 0,
        newStart: 1,
        lines: [
          { kind: "added", oldNo: null, newNo: 1, text: "# مستوى الكهف" },
          { kind: "added", oldNo: null, newNo: 2, text: "" },
          { kind: "added", oldNo: null, newNo: 3, text: "- المدخل: ممر ضيق بإضاءة خافتة" },
          { kind: "added", oldNo: null, newNo: 4, text: "- الأعداء: رماة على الحواف العالية" },
          { kind: "added", oldNo: null, newNo: 5, text: "- الهدف: الوصول إلى البوابة قبل انهيار السقف" },
        ],
      },
    ],
  },
  "README.md": {
    type: "text",
    truncated: false,
    hunks: [
      {
        header: "@@ -1,2 +1,2 @@",
        oldStart: 1,
        newStart: 1,
        lines: [
          { kind: "context", oldNo: 1, newNo: 1, text: "# ShafaqTools" },
          { kind: "deleted", oldNo: 2, newNo: null, text: "Editor helpers." },
          { kind: "added", oldNo: null, newNo: 2, text: "Editor helpers and build scripts." },
        ],
      },
    ],
  },
};

function fail(kind: string, message: string, files?: AffectedFile[]): never {
  throw files ? { kind, message, files } : { kind, message };
}

/** Left-over files that are still among the changes. */
function leftOverOf(r: MockRepo): Unfinished | null {
  const files = (r.unfinished?.files ?? []).filter((f) => r.entries.some((e) => e.path === f.path));
  return r.unfinished && files.length > 0 ? { operation: r.unfinished.operation, files } : null;
}

/** Mirrors `update::name_left_over`. */
function nameLeftOver(files: AffectedFile[]): string {
  const left = files.filter(isLeftOver).map((f) => f.path);
  const unknown = files.filter((f) => f.state === "unknown").map((f) => f.path);
  return (
    (left.length > 0 ? ` Not your changes, but left by it: ${nameFiles(left)}.` : "") +
    (unknown.length > 0
      ? ` Changed too, with content of neither version, so look before you give it up: ${nameFiles(unknown)}.`
      : "")
  );
}

/** Commands that have nothing to do with the open repository. */
const NO_REPOSITORY = new Set([
  "startable",
  "start_repo",
  "clone_repo",
  "clone_progress",
  "cancel_clone",
  "open_repo",
  "start_warning",
  "recent_repos",
  "remove_recent",
  "put_back_recent",
  "tool_versions",
  "unreal_engines",
  "add_engine_folder",
  "remove_engine_folder",
  "get_setting",
  "set_setting",
  "licence_text",
  "typed_message",
  "keep_message",
]);

/** `commit_help` answers, by root. */
let helpByRoot: Record<string, CommitHelp> = {};
/** Another `commit_help` for the big test repository. */
export function mockCommitHelp(help: Partial<CommitHelp>): void {
  helpByRoot[MOCK_ROOT] = { name: "Ayoub Aldroubi", email: "ayoub@example.com", messages: [], template: null, ...help };
}

/** The last identity given out: like in the backend, never one twice. */
let lastGeneration = 0;

/** The repository that the running command took when it started. */
let acting: MockRepo | null = null;

/** Mirrors `Inner::repo`: the open repository, if it is the one that is meant. */
function takeRepo(generation: unknown): MockRepo {
  if (typeof generation !== "number") throw "invalid args `repo`: missing required key repo";
  if (!state.current) fail("no_repository", "No repository is open");
  if (generation !== state.generation) fail("repository_changed", "Another repository was opened.");
  return state.current;
}

function repoOrFail(): MockRepo {
  if (!acting) throw new Error("not a repository command");
  return acting;
}

function checkPaths(paths: unknown): string[] {
  if (!Array.isArray(paths) || paths.some((p) => typeof p !== "string")) {
    // What Tauri sends for an argument it cannot deserialise: a plain string.
    throw "invalid args `paths`: expected a sequence of strings";
  }
  for (const p of paths as string[]) {
    if (!p || p.startsWith("/") || p.includes("\0") || p.split("/").includes("..")) {
      fail("invalid_input", `invalid repository path \`${p}\``);
    }
  }
  return paths as string[];
}

function str(args: Record<string, unknown>, key: string): string {
  const v = args[key];
  if (typeof v !== "string") throw `invalid args \`${key}\`: expected a string`;
  return v;
}

function clone<T>(value: T): T {
  return structuredClone(value);
}

function repoFilesOf(r: MockRepo): MockFiles {
  return (r.files ??= r.summary.root === MOCK_ROOT ? gameFiles() : toolsFiles());
}

function headBranch(r: MockRepo): BranchView | undefined {
  return r.branches.find((b) => b.isHead);
}

let commitCounter = 0;

/** Adds a commit on the head branch and moves its label; returns the id. */
function commitOnHead(r: MockRepo, summary: string): string {
  const head = headBranch(r);
  if (head) head.ahead++;
  const id = hex(Date.now() % 1_000_000 + ++commitCounter * 7919);
  const parent = head ? tipOf(r, head.name) : (r.summary.detachedAt ?? undefined);
  r.history.unshift({
    id,
    shortId: id.slice(0, 7),
    parents: parent ? [parent] : [],
    summary,
    authorName: "Ayoub Aldroubi",
    time: Math.floor(Date.now() / 1000),
    refs: [],
    graph: { column: 0, parentColumns: [], width: 1 },
  });
  if (head) {
    removeLabel(r, head.name, "local");
    addLabel(r, id, { name: head.name, kind: "local" });
  } else if (r.summary.detachedAt) {
    r.summary.detachedAt = id;
    r.loose = true;
  }
  return id;
}

/** Mirrors `history::tips_signature`: every label's commit plus the head branch. */
function tipsSignature(r: MockRepo): string {
  const tips = [...r.refs.entries()]
    .flatMap(([id, labels]) => labels.filter((l) => l.kind !== "tag").map((l) => `${l.kind}:${l.name}=${id}`))
    .sort();
  const text = `${tips.join(",")}|head=${headBranch(r)?.name ?? r.summary.detachedAt ?? ""}`;
  let h = 5381;
  for (let i = 0; i < text.length; i++) h = ((h * 33) ^ text.charCodeAt(i)) >>> 0;
  return h.toString(16).padStart(16, "0");
}

const handlers: Record<string, (args: Record<string, unknown>) => unknown> = {
  compare_check: () => {
    if (editorOpen) fail("compare_running", "");
    return comparison;
  },
  compare_prepare: () => ({ id: "prepared", engine: comparison.engine }),
  compare_open: () => {
    editorOpen = true;
    return null;
  },
  cancel_compare: () => null,
  unreal_engines: () => engines,
  add_engine_folder: ({ folder }) => (engines = [...engines, { version: "5.6.1", folder: folder as string, added: true }]),
  remove_engine_folder: ({ folder }) => (engines = engines.filter((e) => e.folder !== folder)),
  open_repo(args) {
    const path = str(args, "path").replace(/[\\/]+$/, "");
    const r = [...state.repos.values()].find(
      (x) => x.summary.root.toLowerCase() === path.toLowerCase() || path.toLowerCase().startsWith(x.summary.root.toLowerCase() + "\\"),
    );
    if (!r) fail("not_a_repository", `not a git repository: ${path}`);
    if (currentGitCase() === "unsupported" && r.summary.root === MOCK_TOOLS_ROOT) {
      fail("unsupported_repository", `\`${path}\` uses sha256 object ids; Barrage works with SHA-1 repositories only`);
    }
    const generation = args.generation as number;
    // Mirrors `Inner::publish`: the open that started last stays.
    if (generation < state.generation) fail("repository_changed", "Another repository was opened.");
    state.current = r;
    if (r.summary.root === MOCK_ROOT) enterGitCase(r, currentGitCase());
    state.generation = generation;
    assetsLoaded = null;
    if (urlParam("keeper") === "off") mockRealLocks();
    const now = Math.floor(Date.now() / 1000);
    state.recents = [
      { path: r.summary.root, name: r.summary.name, lastOpened: now, exists: true },
      ...state.recents.filter((x) => x.path.toLowerCase() !== r.summary.root.toLowerCase()),
    ];
    return { ...clone(r.summary), generation, watching: true, warnings: [] } satisfies RepoSummary;
  },

  head() {
    const { branch, detachedAt } = repoOrFail().summary;
    return { branch, detachedAt } satisfies HeadView;
  },

  start_warning() {
    return null;
  },

  recent_repos() {
    return clone(state.recents);
  },

  remove_recent(args) {
    const path = str(args, "path").toLowerCase();
    const gone = state.recents.filter((r) => r.path.toLowerCase() === path);
    state.recents = state.recents.filter((r) => !gone.includes(r));
    forgotten.push(...gone);
    return gone.map((r) => {
      const { summary = "", description = "" } = state.messages.get(r.path) ?? {};
      state.messages.delete(r.path);
      return { path: r.path, lastOpened: r.lastOpened, summary, description };
    }) satisfies RemovedRecent[];
  },

  put_back_recent(args) {
    const removed = args.removed as RemovedRecent[];
    const paths = removed.map((r) => r.path);
    for (const { path, summary, description } of removed) if (summary || description) state.messages.set(path, { summary, description });
    const isListed = (path: string) => state.recents.some((r) => r.path === path);
    const back = forgotten.filter((r) => paths.includes(r.path) && !isListed(r.path));
    forgotten = forgotten.filter((r) => !paths.includes(r.path));
    state.recents = [...state.recents, ...back].sort((a, b) => b.lastOpened - a.lastOpened);
    return null;
  },

  detect_default_branch() {
    const r = repoOrFail();
    if (!r.summary.remote) fail("no_remote", "This repository has no remote named origin.");
    r.summary.defaultBranch = "origin/main";
    if (r.lockability.state === "unavailable" && r.lockability.kind === "no_default_branch") {
      r.lockability = { state: "ok" };
    }
    if ("kind" in r.lockRules && r.lockRules.kind === "no_default_branch") {
      r.lockRules = { patterns: ["*.uasset", "*.umap"], source: "origin/main", nested: [] };
    }
    return "origin/main";
  },

  get_status() {
    const r = repoOrFail();
    const view: StatusView = {
      root: r.summary.root,
      generation: state.generation,
      entries: clone(r.entries),
      lockability: clone(r.lockability),
      lfsMissing: currentGitCase() === "no-lfs" && !lfsSetUp,
      unfinished: clone(leftOverOf(r)),
      unfinishedError:
        currentGitCase() === "unfinished-unknown" ? "git diff-tree failed: bad object 1f0c3a7" : null,
      merging: clone(merging),
    };
    return view;
  },

  stage_all(args) {
    const r = repoOrFail();
    const paths = checkPaths(args.paths);
    const conflicts = paths.filter((p) => r.entries.some((e) => e.path === p && e.conflicted));
    const nested = paths.filter((p) => p === NESTED);
    const leftOver = paths.filter((p) => leftOverOf(r)?.files.some((f) => f.path === p));
    const out = [...conflicts, ...nested, ...leftOver];
    handlers.stage_paths({ paths: paths.filter((p) => !out.includes(p)) });
    return { conflicts, nested, leftOver, replaced: [] } satisfies LeftOut;
  },

  stage_paths(args) {
    const r = repoOrFail();
    if (checkPaths(args.paths).includes(NESTED)) {
      fail(
        "nested_repository",
        "`Plugins/Water` is a Git repository of its own: staging it would record a link to a commit, without its files",
      );
    }
    if (currentGitCase() === "no-lfs" && !lfsSetUp && checkPaths(args.paths).some((p) => /\.(uasset|umap)$/.test(p))) {
      fail("lfs_not_set_up", "Git LFS is not set up. Large files would go into git itself, for good.");
    }
    for (const p of checkPaths(args.paths)) {
      const e = r.entries.find((x) => x.path === p);
      if (e?.conflicted) {
        e.conflicted = false;
        e.staged = "M";
        e.indexOid = mockOid();
        continue;
      }
      if (!e || !e.unstaged) continue;
      if (e.unstaged === "?") e.staged = "A";
      else if (e.unstaged === "D") e.staged = "D";
      else e.staged = e.staged === "A" ? "A" : e.unstaged;
      e.unstaged = null;
      e.indexOid = e.staged === "D" ? null : mockOid();
    }
    return [];
  },

  undo_stage() {
    repoOrFail();
    return [];
  },

  unstage_paths(args) {
    const r = repoOrFail();
    const conflicts = r.entries.filter((e) => e.conflicted && checkPaths(args.paths).includes(e.path));
    if (conflicts.length > 0) {
      const names = conflicts.map((e) => e.path);
      fail(
        "conflicts",
        `unstaging would end a conflict without resolving it: ${nameFiles(names)}`,
        names.map((path) => ({ path, state: "named", isNew: false })),
      );
    }
    for (const p of checkPaths(args.paths)) {
      const e = r.entries.find((x) => x.path === p);
      if (!e || !e.staged) continue;
      if (e.staged === "A") e.unstaged = "?";
      else e.unstaged = e.unstaged ?? e.staged;
      e.staged = null;
    }
    return [];
  },

  discard_paths(args) {
    const r = repoOrFail();
    const paths = checkPaths(args.paths);
    const targets = r.entries.filter((e) => paths.includes(e.path));
    const untracked = targets.find((e) => e.unstaged === "?");
    if (untracked) {
      fail("untracked_discard", `refusing to discard untracked file \`${untracked.path}\``);
    }
    const id = String(++discards);
    thrownAway.set(id, targets.map((e) => ({ ...e })));
    for (const e of targets) e.unstaged = null;
    r.entries = r.entries.filter((e) => e.staged || e.unstaged);
    return { discarded: targets.length > 0 ? { id, files: targets.length } : null, failed: null };
  },

  change_lines(args) {
    const r = repoOrFail();
    const entry = r.entries.find((e) => e.path === str(args, "path"));
    if (!entry) fail("diff_changed", "the file changed in the meantime, look at it again");
    const lines = args!.lines as DiffLine[];
    if (args!.to !== "discard") return { discarded: null, failed: null };
    const id = String(++discards);
    thrownAway.set(id, [{ ...entry }]);
    return { discarded: lines.length > 0 ? { id, files: 1 } : null, failed: null };
  },

  undo_discard(args) {
    const r = repoOrFail();
    const back = thrownAway.get(str(args, "id")) ?? [];
    thrownAway.delete(str(args, "id"));
    r.entries = [...r.entries.filter((e) => !back.some((b) => b.path === e.path)), ...back];
    return [];
  },

  revert_preview(args) {
    const r = repoOrFail();
    const files = filesOf(r, str(args, "id")).map((f) => f.path);
    const time = Math.floor(Date.now() / 1000) - 4 * 86_400;
    return {
      summary: r.history.find((c) => c.id === args.id)?.summary ?? "",
      head: r.history[0].id,
      files,
      since:
        currentGitCase() === "revert-stops"
          ? [{ path: files[0] ?? "Config/DefaultGame.ini", yours: null, authorName: "Omar Saleh", time }]
          : [],
      inTheWay: [],
    } satisfies RevertView;
  },

  revert(args) {
    const r = repoOrFail();
    if (r.history[0].id !== args.head) fail("invalid_input", "the last commit is another one now");
    return commitOnHead(r, `Revert "${r.history.find((c) => c.id === args.id)?.summary}"`);
  },

  can_undo_commit(args) {
    return repoOrFail().history[0].id === args.id && lastCommit?.id === args.id;
  },

  commit_help() {
    const { root } = repoOrFail().summary;
    return clone(
      (helpByRoot[root] ??= {
        name: "Ayoub Aldroubi",
        email: "ayoub@example.com",
        messages: ["feat(level): hero door and lighting pass\n\nThe door opens from both sides.", "fix(level): door collision on stairs", "إضافة صوت الباب"],
        template: null,
      }),
    ) satisfies CommitHelp;
  },

  set_identity(args) {
    const { root } = repoOrFail().summary;
    const [name, email] = [str(args, "name").trim(), str(args, "email").trim()];
    if (!name) fail("invalid_input", "write a name");
    if (!email.includes("@")) fail("invalid_input", "write an e-mail address");
    helpByRoot[root] = { ...(helpByRoot[root] ?? { messages: [], template: null }), name, email };
    return null;
  },

  undo_commit(args) {
    const r = repoOrFail();
    if (!lastCommit || lastCommit.id !== args.id || r.history[0].id !== args.id)
      return fail("invalid_input", "this is not the last commit any more");
    const { message, entries } = lastCommit;
    lastCommit = null;
    r.history.shift();
    const head = headBranch(r);
    if (head) {
      head.ahead--;
      addLabel(r, r.history[0].id, { name: head.name, kind: "local" });
    }
    r.entries = [...entries, ...r.entries.filter((e) => !entries.some((x) => x.path === e.path))];
    return message;
  },

  kept() {
    repoOrFail();
    return [...thrownAway]
      .map(([id, files]) => ({ id, time: Date.now(), files: files.map((e) => e.path) }))
      .reverse() satisfies Kept[];
  },

  kept_commits() {
    repoOrFail();
    return [] satisfies KeptCommit[];
  },

  get_commit_back() {
    return fail("invalid_input", "this is not kept");
  },

  undo_discard_over(args) {
    handlers.undo_discard({ id: args.id });
    return { discarded: null, failed: null } satisfies DiscardResult;
  },

  merge_versions(args) {
    repoOrFail();
    const isMap = /\.umap$/.test(str(args, "path"));
    const day = 86_400;
    const now = Math.floor(Date.now() / 1000);
    const gone = currentGitCase() === "merge-deleted" && isMap;
    return {
      mine: { size: isMap ? 50_541_363 : 2_150, authorName: "Ayoub Aldroubi", time: now - 3 * 3600 },
      theirs: { size: gone ? null : isMap ? 50_226_790 : 2_048, authorName: "Omar Saleh", time: now - 4 * day },
    } satisfies MergeVersions;
  },

  take_version(args) {
    const r = repoOrFail();
    const path = str(args, "path");
    if (!merging) fail("invalid_input", "no merge is open here");
    r.entries = r.entries.filter((e) => e.path !== path);
    if (args.side === "theirs") r.entries.push(entry(path, "M", null, false));
    if (!merging!.solved.includes(path)) merging!.solved.push(path);
    return { discarded: { id: "1", files: 1 }, failed: null } satisfies DiscardResult;
  },

  put_old_version(args) {
    const r = repoOrFail();
    const path = str(args, "path");
    if (!r.entries.some((e) => e.path === path)) r.entries.push(entry(path, null, "M", false));
    return { discarded: { id: "1", files: 1 }, failed: null } satisfies DiscardResult;
  },

  unresolve(args) {
    const e = repoOrFail().entries.find((x) => x.path === str(args, "path"));
    if (!merging || !e) return fail("invalid_input", "no merge is open here");
    Object.assign(e, { conflicted: true, staged: null, unstaged: "U" });
    merging.solved = merging.solved.filter((p) => p !== e.path);
  },

  abort_merge() {
    const r = repoOrFail();
    const before = r.entries.length;
    r.entries = r.entries.filter((e) => !e.conflicted && !merging?.solved.includes(e.path));
    const files = before - r.entries.length;
    merging = null;
    return { discarded: files ? { id: "2", files } : null, failed: null } satisfies DiscardResult;
  },

  restore_left_over(args) {
    const r = repoOrFail();
    const files = leftOverOf(r)?.files ?? [];
    const safe = (p: string) =>
      files.some((f) => f.path === p && isRestorable(f)) && r.entries.some((e) => e.path === p && !e.staged);
    const paths = checkPaths(args.paths);
    handlers.discard_paths({ paths: paths.filter(safe) });
    return paths.filter((p) => !safe(p));
  },

  commit(args) {
    const r = repoOrFail();
    const message = str(args, "message");
    const left = (leftOverOf(r)?.files ?? []).filter((f) => r.entries.some((e) => e.path === f.path && e.staged));
    if (left.length > 0 && args.withLeftOver !== true) {
      fail(
        "left_over_staged",
        "the commit would contain files that a switch or pull left over, which would undo or repeat somebody's work",
        left,
      );
    }
    if (!message.trim()) fail("invalid_input", "commit message is empty");
    if (!merging && !r.entries.some((e) => e.staged)) fail("process", "nothing to commit");
    merging = null;
    const before = clone(r.entries.filter((e) => e.staged));
    const committed: CommitFile[] = r.entries
      .filter((e) => e.staged)
      .map((e) => ({ path: e.path, status: e.staged as CommitFile["status"], renamedFrom: e.renamedFrom }));
    for (const e of r.entries) e.staged = null;
    r.entries = r.entries.filter((e) => e.unstaged);
    const id = commitOnHead(r, message.split("\n")[0]);
    r.commitFiles.set(id, committed);
    lastCommit = { id, message, entries: before };
    return id;
  },

  file_diff(args) {
    const e = repoOrFail().entries.find((x) => x.path === args.path);
    const isNew = e?.unstaged === "?" || e?.staged === "A";
    const path = str(args, "path");
    const kind: FileDiff["kind"] =
      DIFFS[path] ??
      (/\.(uasset|umap)$/.test(path)
        ? { type: "binary", oldSize: isNew ? null : 1_310_720, newSize: 1_335_296, isLfs: true }
        : { type: "text", truncated: false, hunks: [] });
    return { path, kind: clone(kind) } satisfies FileDiff;
  },

  list_branches() {
    const r = repoOrFail();
    return clone(r.branches).map((b) => {
      const tip = tipOf(r, b.name);
      return { ...b, tipSummary: r.history.find((x) => x.id === tip)?.summary ?? null };
    });
  },

  commit_files(args) {
    const r = repoOrFail();
    const id = str(args, "id");
    if (!/^[0-9a-f]{40}$/i.test(id)) fail("invalid_input", `\`${id}\` is not a commit id`);
    return { files: clone(filesOf(r, id)), truncated: false } satisfies CommitFiles;
  },

  search_history(args) {
    const r = repoOrFail();
    const words = str(args, "text").toLowerCase().split(/\s+/).filter(Boolean);
    const found = r.history.filter((c) =>
      words.every((w) => `${c.summary} ${c.authorName}`.toLowerCase().includes(w) || c.id.startsWith(w)),
    );
    return { commits: found.map((c) => foundCommit(c, null)), looked: r.history.length, done: true } satisfies SearchPage;
  },

  file_history(args) {
    const r = repoOrFail();
    const path = str(args, "path");
    checkPaths([path]);
    const skip = Number(args.skip ?? 0);
    return r.history
      .filter((c) => filesOf(r, c.id).some((f) => f.path === path))
      .slice(skip, skip + Number(args.limit ?? 100))
      .map((c) => foundCommit(c, path));
  },

  commit_description(args) {
    const r = repoOrFail();
    const id = str(args, "id");
    if (!/^[0-9a-f]{40}$/i.test(id)) fail("invalid_input", `\`${id}\` is not a commit id`);
    return descriptions[r.history.find((c) => c.id === id)?.summary ?? ""] ?? "";
  },

  commit_file_diff(args) {
    const r = repoOrFail();
    const id = str(args, "id");
    const path = str(args, "path");
    if (!/^[0-9a-f]{40}$/i.test(id)) fail("invalid_input", `\`${id}\` is not a commit id`);
    checkPaths([path]);
    const file = filesOf(r, id).find((f) => f.path === path);
    const kind: FileDiff["kind"] = file
      ? commitDiff(path, file.status, parseInt(id.slice(0, 6), 16))
      : { type: "text", truncated: false, hunks: [] };
    return { path, kind } satisfies FileDiff;
  },

  list_remote_branches() {
    return clone(repoOrFail().remotes);
  },

  create_branch(args) {
    const r = repoOrFail();
    const name = str(args, "name");
    if (!/^[\w./-]+$/.test(name) || name.endsWith("/") || name.includes("..")) {
      fail("invalid_ref_name", `\`${name}\` is not a valid branch name`);
    }
    const other = r.branches.find((b) => b.name !== name && b.name.toLowerCase() === name.toLowerCase());
    if (other) {
      fail(
        "branch_case_mismatch",
        `\`${name}\` differs from the existing \`${other.name}\` only in upper and lower case`,
      );
    }
    if (r.branches.some((b) => b.name === name)) fail("process", `a branch named '${name}' already exists`);
    const start = typeof args.start === "string" ? args.start : "HEAD";
    const from = start === "HEAD" ? headBranch(r)?.name : start;
    const here = start === "HEAD" ? r.summary.detachedAt : null;
    const tip = here ?? (from ? tipOf(r, from) : undefined);
    if (!tip) fail("invalid_ref_name", `\`${start}\` is not a valid start point`);
    const remote = r.remotes.find((x) => x.name === start);
    r.branches.push(branch(name, remote ? remote.name : null, 0, 0, false));
    r.branches.sort((a, b) => a.name.localeCompare(b.name));
    addLabel(r, tip, { name, kind: "local" });
    if (here) r.loose = false;
    return null;
  },

  switch_branch(args) {
    const r = repoOrFail();
    const name = str(args, "name");
    const leftBefore = leftOverOf(r);
    if (leftBefore?.files.some(isLeftOver)) {
      fail(
        "partly_updated",
        `an earlier ${leftBefore.operation} did not put every file in place.${nameLeftOver(leftBefore.files)}`,
        leftBefore.files,
      );
    }
    if (r.entries.some((e) => (e.unstaged && e.unstaged !== "?") || e.staged || e.conflicted)) {
      fail("dirty_worktree", "commit or discard your changes before switching branches");
    }
    const target = r.branches.find((b) => b.name === name);
    if (!target) fail("process", `pathspec '${name}' did not match any branch`);
    if (r.loose) {
      fail(
        "unreferenced_commits",
        `no branch or tag holds the commits up to ${r.summary.detachedAt}: switching away would lose them`,
      );
    }
    for (const b of r.branches) b.isHead = b === target;
    r.summary.branch = name;
    r.summary.detachedAt = null;
    if (currentGitCase() === "switch-in-use") {
      // Like git: the branch changed, the files that are open did not.
      r.entries = IN_USE.map((p) => entry(p, null, "M", true));
      const files = IN_USE.map((path): AffectedFile => ({ path, state: "previous", isNew: false }));
      r.unfinished = { operation: "switch", files };
      fail(
        "files_in_use",
        `\`${name}\` is checked out now, but not every file is in place. git could not replace or remove ${nameFiles(IN_USE)}, probably open in another program.${nameLeftOver(files)} Committing them would undo or repeat somebody's work.`,
        files,
      );
    }
    return null;
  },

  recent_branches() {
    return ["feature/hero-level", "main", "gone/branch"];
  },

  rename_branch(args) {
    const r = repoOrFail();
    const [old, name] = [str(args, "old"), str(args, "new")];
    if (!/^[\w./-]+$/.test(name)) fail("invalid_ref_name", `\`${name}\` is not a valid branch name`);
    if (r.branches.some((b) => b.name === name)) fail("process", `a branch named '${name}' already exists`);
    r.branches = r.branches.map((b) =>
      b.name === old ? { ...b, name, upstream: null, ahead: 0, behind: 0 } : b,
    );
    return null;
  },

  merged_branches() {
    const r = repoOrFail();
    return r.branches
      .filter((b) => !b.isHead && b.name !== "main" && b.upstream !== null && b.ahead === 0)
      .map((b) => ({ name: b.name, time: Math.floor(Date.now() / 1000) - 86_400 })) satisfies MergedBranch[];
  },

  list_tags() {
    const r = repoOrFail();
    return r.history.flatMap((c) =>
      (r.refs.get(c.id) ?? [])
        .filter((x) => x.kind === "tag")
        .map((x) => ({ name: x.name, commit: c.id, time: c.time, summary: c.summary })),
    ) satisfies Tag[];
  },

  create_tag(args) {
    const r = repoOrFail();
    const name = str(args, "name");
    if (!/^[\w./-]+$/.test(name)) fail("invalid_ref_name", `invalid name \`${name}\``);
    if ([...r.refs.values()].flat().some((x) => x.kind === "tag" && x.name === name)) {
      fail("invalid_input", `there is a tag \`${name}\` already`);
    }
    addLabel(r, str(args, "commit"), { name, kind: "tag" });
    return null;
  },

  push_tag() {
    return null;
  },

  delete_tag(args) {
    removeLabel(repoOrFail(), str(args, "name"), "tag");
    return null;
  },

  delete_merged(args) {
    const r = repoOrFail();
    r.branches = r.branches.filter((b) => !(args.names as string[]).includes(b.name));
    return null;
  },

  delete_branch(args) {
    const r = repoOrFail();
    const name = str(args, "name");
    const b = r.branches.find((x) => x.name === name);
    if (!b) fail("process", `branch '${name}' not found`);
    if (b.isHead) fail("process", `cannot delete branch '${name}' checked out`);
    r.branches = r.branches.filter((x) => x !== b);
    removeLabel(r, name, "local");
    return null;
  },

  fetch() {
    repoOrFail();
    return null;
  },

  check_server() {
    repoOrFail();
    return null;
  },

  pull() {
    const r = repoOrFail();
    const head = headBranch(r);
    if (!head) fail("detached_head", "HEAD is detached: no branch is checked out");
    const which = currentGitCase();
    if (which?.startsWith("diverged") && head.behind > 0) {
      fail("diverged", "Your branch and the remote have both changed. Fast-forward isn't possible.");
    }
    if (which === "behind-dirty" && head.behind > 0) {
      fail("would_overwrite", "Your local changes to the following files would be overwritten by merge. Please commit your changes or stash them before you merge.");
    }
    if (which === "no-upstream") fail("no_upstream", `\`${head.name}\` has no upstream to pull from`);
    if (which === "pull-in-use" && head.behind > 0) {
      const left = leftOverOf(r);
      if (left) {
        fail(
          "partly_updated",
          `files left by an earlier attempt are in the way of the pull.${nameLeftOver(left.files)} git said: Your local changes would be overwritten by merge`,
          left.files,
        );
      }
      if (!pullStopped) {
        pullStopped = true;
        r.entries = PULLED.map((p, i) => entry(p, null, i === 0 ? "?" : "M", true));
        const files = PULLED.map((path, i): AffectedFile => ({ path, state: "incoming", isNew: i === 0 }));
        r.unfinished = { operation: "pull", files };
        fail(
          "files_in_use",
          `the pull stopped half way: \`${head.name}\` did not move, but the folder is partly updated. git could not replace or remove ${nameFiles(IN_USE.slice(0, 1))}, probably open in another program.${nameLeftOver(files)} Committing them would undo or repeat somebody's work.`,
          [...files, { path: IN_USE[0], state: "inUse", isNew: false }],
        );
      }
    }
    head.behind = 0;
    return null;
  },

  combine_preview() {
    const r = repoOrFail();
    const head = headBranch(r);
    if (!head) fail("detached_head", "HEAD is detached: no branch is checked out");
    if (!head.upstream) fail("no_upstream", `\`${head.name}\` has no upstream to combine with`);
    if (head.behind === 0) fail("invalid_input", "nothing to combine");
    const which = currentGitCase();
    const day = 86_400;
    const now = Math.floor(Date.now() / 1000);
    return {
      branch: head.name,
      upstream: head.upstream,
      ours: "a".repeat(40),
      theirs: "b".repeat(40),
      oursCount: head.ahead,
      theirsCount: head.behind,
      commits: [
        { id: "1".repeat(40), summary: "fix(ai): archer keeps its distance", authorName: "Sara Haddad", time: now - day },
        { id: "2".repeat(40), summary: "feat(audio): footsteps on stone", authorName: "Omar Saleh", time: now - 2 * day },
        { id: "3".repeat(40), summary: "chore(level): move the spawn point", authorName: "Sara Haddad", time: now - 2 * day },
      ].slice(0, head.behind),
      files:
        which === "diverged-both" || which === "diverged-name"
          ? []
          : [
              "Content/Blueprints/AI/BP_Archer.uasset",
              "Content/Audio/SC_StepsStone.uasset",
              "Content/Audio/SC_StepsWood.uasset",
              "Content/Maps/L_Spawn.umap",
              r.entries[0]?.path ?? "Config/DefaultEngine.ini",
            ],
      both:
        which === "diverged-both"
          ? [{ path: "Content/Maps/L_HeroLevel.umap", yours: null, authorName: "Omar Saleh", time: now - 2 * day }]
          : which === "diverged-choose"
            ? [
                { path: "Content/Maps/L_HeroLevel.umap", yours: null, authorName: "Omar Saleh", time: now - 2 * day },
                { path: "Config/DefaultGame.ini", yours: null, authorName: "Sara Haddad", time: now - 3 * day },
              ]
          : which === "diverged-name"
            ? [{ path: "Config/hero.ini", yours: "Config/Hero.ini", authorName: "Omar Saleh", time: now - 2 * day }]
            : [],
      choosable: which === "diverged-choose",
      inTheWay:
        which?.endsWith("-dirty") && r.entries[0]
          ? [{ path: r.entries[0].path, yours: null, authorName: "Omar Saleh", time: now - 2 * day }]
          : [],
    } satisfies CombineView;
  },

  update_preview(args) {
    const from = str(args, "from");
    const r = repoOrFail();
    const head = headBranch(r)!;
    if (from === head.name || ![...r.branches, ...r.remotes].some((b) => b.name === from)) {
      fail("invalid_input", `\`${from}\` is not another branch`);
    }
    if (r.updated?.has(from)) fail("invalid_input", "nothing to combine");
    const { behind } = head;
    head.behind = 3;
    const view = handlers.combine_preview({}) as CombineView;
    head.behind = behind;
    return { ...view, upstream: from };
  },

  update_from(args) {
    const r = repoOrFail();
    (r.updated ??= new Set()).add(str(args, "from"));
    headBranch(r)!.ahead += 1;
    return null;
  },

  pull_choosing(args) {
    const r = repoOrFail();
    const paths = checkPaths(args.paths);
    const head = headBranch(r);
    if (head) head.behind = 0;
    if (args.side === "theirs") r.entries = r.entries.filter((e) => !paths.includes(e.path));
    return { notBack: [], failed: null } satisfies PullResult;
  },

  combine_versions(args) {
    return handlers.merge_versions({ path: str(args, "path") });
  },

  combine() {
    const r = repoOrFail();
    const head = headBranch(r)!;
    head.ahead += 1;
    head.behind = 0;
    return null;
  },

  push_size(args) {
    const b = repoOrFail().branches.find((x) => x.name === str(args, "branch"));
    return { commits: b?.ahead ?? 0, files: 14, bytes: 2_469_606_195, unmeasured: 0 };
  },

  push(args) {
    const r = repoOrFail();
    const name = str(args, "branch");
    const b = r.branches.find((x) => x.name === name);
    if (!b) fail("process", `src refspec ${name} does not match any`);
    if (b.behind > 0) fail("rejected_non_fast_forward", "the remote has commits you do not have; pull first");
    if (!b.upstream && args.setUpstream !== true) {
      fail("process", `the branch ${name} has no upstream branch`);
    }
    b.ahead = 0;
    b.gone = false;
    const upstream = b.upstream ?? `origin/${name}`;
    b.upstream = upstream;
    const tip = tipOf(r, name);
    if (tip) {
      removeLabel(r, upstream, "remote");
      addLabel(r, tip, { name: upstream, kind: "remote" });
      r.remotes = remotesOf(r);
    }
    return null;
  },

  network_progress() {
    repoOrFail();
    return null;
  },

  changed_elsewhere() {
    repoOrFail();
    return clone(elsewhere);
  },

  read_picture(args) {
    repoOrFail();
    return pictures.get(`${str(args, "at")}:${str(args, "path")}`) ?? { state: "none" };
  },

  fetch_picture(args) {
    repoOrFail();
    const key = `${str(args, "at")}:${str(args, "path")}`;
    pictures.set(key, { state: "here", data: MOCK_PICTURE, size: 1_887_436 });
    return null;
  },

  cancel_network() {
    networks.get(repoOrFail())?.();
    return null;
  },

  history_page(args) {
    const r = repoOrFail();
    const skip = Number(args.skip ?? 0);
    const limit = Math.min(Number(args.limit ?? 100), 1000);
    layoutRows(r.history);
    const head = headBranch(r)?.name;
    const rows = clone(r.history.slice(skip, skip + limit));
    for (const row of rows) {
      const labels: RefLabel[] = (r.refs.get(row.id) ?? []).map((x) => ({
        name: x.name,
        kind: x.kind === "local" && x.name === head ? "head" : x.kind,
      }));
      if (row.id === r.summary.detachedAt) labels.push({ name: "HEAD", kind: "head" });
      row.refs = labels.sort((a, b) => KIND_ORDER[a.kind] - KIND_ORDER[b.kind] || a.name.localeCompare(b.name));
    }
    return { rows, hasMore: skip + limit < r.history.length, tipsSignature: tipsSignature(r) } satisfies HistoryPage;
  },

  lock_rules() {
    const r = repoOrFail();
    if ("kind" in r.lockRules) fail(r.lockRules.kind, r.lockRules.message);
    const which = assetsCase ?? urlParam("assets");
    return { ...clone(r.lockRules), ...(which === "nothing" ? { patterns: [] } : {}) } satisfies LockRules;
  },

  async load_assets() {
    const r = repoOrFail();
    const generation = state.generation;
    const which = assetsCase ?? (urlParam("assets") as MockAssetsCase | null);
    if (which === "loading") await new Promise(() => {});
    if (LIST_DELAY_MS && !assetsLoaded) await new Promise((done) => setTimeout(done, LIST_DELAY_MS));
    if (generation !== state.generation) fail("cancelled", "another repository was opened");
    assetsLoaded = null;
    if (which === "error") fail("timeout", "git ls-tree timed out after 600 s");
    if (which === "overridden") {
      fail("attributes_overridden", ".git/info/attributes may override the rules of the default branch");
    }
    if ("kind" in r.lockRules) fail(r.lockRules.kind, r.lockRules.message);
    const list: MockAssetList = {
      revision: 0,
      onBranch: which === "nothing" || which === "nomatch" ? [] : r.assets,
      entries: which === "nothing" || which === "nomatch" ? [] : clone(r.entries),
      locks: clone(r.lockRules.mockLocks ?? null),
    };
    // Like the backend: the same content keeps its revision.
    const content = JSON.stringify([generation, which, list.entries, list.locks]);
    if (content !== assetsContent) assetsRevision++;
    assetsContent = content;
    list.revision = assetsRevision;
    assetsLoaded = list;
    const names = which === "unlisted" ? ["Content/Old/caf\\xE9.uasset", "Content/Imported/a\\b.uasset"] : [];
    return {
      generation,
      revision: list.revision,
      source: r.lockRules.source,
      tree: hex(generation + (which ? 1000 : 0)),
      total: withNewFiles(list).length,
      unlisted: names,
      unlistedTotal: names.length,
    } satisfies AssetsSummary;
  },

  assets_page(args) {
    repoOrFail();
    if (!assetsLoaded) fail("assets_not_loaded", "the protected files are not listed yet");
    return mockAssetsPage(
      assetsLoaded,
      args.query as AssetQuery,
      Number(args.offset),
      Number(args.limit),
      args.facets === true,
    ) satisfies AssetsPage;
  },

  tool_versions() {
    return clone(state.tools) satisfies ToolVersions;
  },

  lfs_ready() {
    repoOrFail();
    return currentGitCase() !== "no-lfs" || lfsSetUp;
  },

  allow_long_paths() {
    repoOrFail();
    return null;
  },

  set_up_lfs() {
    repoOrFail();
    lfsSetUp = true;
    return null;
  },

  apply_large_repo_settings() {
    optimised.add(repoOrFail());
    return null;
  },

  large_repo_settings() {
    return optimised.has(repoOrFail());
  },

  remove_large_repo_settings() {
    optimised.delete(repoOrFail());
    return null;
  },

  get_setting(args) {
    return state.settings.get(settingKey(args)) ?? null;
  },

  set_setting(args) {
    const key = settingKey(args);
    const value = str(args, "value");
    if (!ALLOWED_SETTINGS[key].includes(value)) {
      fail("invalid_input", `\`${value}\` is not a valid value for \`${key}\``);
    }
    state.settings.set(key, value);
    return null;
  },

  repo_files() {
    return clone(viewOf(repoFilesOf(repoOrFail())));
  },

  suggest_repo_file(args) {
    return suggest(repoFilesOf(repoOrFail()), str(args, "id") as RepoFileId, args.options as SuggestOptions);
  },

  create_repo_file(args) {
    const f = repoFilesOf(repoOrFail());
    const id = str(args, "id") as RepoFileId;
    if (f.states[id]) fail("file_exists", `${viewOf(f).files.find((x) => x.id === id)!.name} is there already. Gate did not change it.`);
    f.states[id] = { state: "found", foundName: viewOf(f).files.find((x) => x.id === id)!.name };
    f.texts[id] = str(args, "text");
    return null;
  },

  repair_repo_file(args) {
    const f = repoFilesOf(repoOrFail());
    const id = str(args, "id") as RepoFileId;
    const was = f.states[id];
    if (was?.state !== "wrongName" && was?.state !== "utf16") fail("file_changed", "The file was changed in the meantime, so Gate left it as it is.");
    f.states[id] = { state: "found", foundName: viewOf(f).files.find((x) => x.id === id)!.name };
    return was!.state === "utf16" ? { kind: "recoded", big_endian: false } : { kind: "renamed", from: was!.foundName! };
  },

  undo_repair_repo_file(args) {
    const f = repoFilesOf(repoOrFail());
    const done = args.done as Repair;
    f.states[str(args, "id") as RepoFileId] =
      done.kind === "renamed" ? { state: "wrongName", foundName: done.from } : { state: "utf16", foundName: ".gitignore" };
    return null;
  },

  missing_ignore: () => noIgnore,

  missing_assets: () => clone(notArrived),
  async download_missing() {
    await networkDelay("download", repoOrFail());
    notArrived = notOnServer;
    return clone(notArrived);
  },

  empty_folders: () => ["Content/Audio/Voice", "Content/Characters/Boss", "Content/Tests"],
  keep_folders: (args) => clone(args.folders as string[]),
  undo_keep_folders: () => null,

  undo_repo_file(args) {
    const f = repoFilesOf(repoOrFail());
    const id = str(args, "id") as RepoFileId;
    if (f.texts[id] !== str(args, "text")) fail("file_changed", `${viewOf(f).files.find((x) => x.id === id)!.name} was changed after Gate created it, so it stays.`);
    delete f.states[id];
    delete f.texts[id];
    return null;
  },

  can_undo_repo_file(args) {
    const now = repoFilesOf(repoOrFail()).texts[str(args, "id") as RepoFileId];
    return args.added ? (now?.endsWith(str(args, "text")) ?? false) : now === str(args, "text");
  },

  // The browser has no other programs to open.
  open_file: () => null,
  show_in_explorer: () => null,
  open_terminal: () => null,

  licence_text(args) {
    return licenceOf(str(args, "id"), args.year as number, str(args, "holder"));
  },

  add_rules(args) {
    const f = repoFilesOf(repoOrFail());
    const there = (f.texts.gitignore ?? "").split("\n");
    const added = (args.rules as string[])
      .filter((r) => !there.includes(r))
      .map((r) => `${r}\n`)
      .join("");
    f.texts.gitignore = (f.texts.gitignore ?? "") + added;
    return added;
  },

  ignore(args) {
    const r = repoOrFail();
    const paths = checkPaths(args.paths);
    const [first] = paths;
    const folder = first.slice(0, first.lastIndexOf("/") + 1);
    const ending = first.slice(first.lastIndexOf("."));
    const isMet = (path: string) =>
      args.target === "file"
        ? paths.includes(path)
        : args.target === "kind"
          ? path.endsWith(ending)
          : path.startsWith(folder);
    const rules =
      args.target === "file" ? paths.map((p) => `/${p}`) : [args.target === "kind" ? `*${ending}` : `/${folder}`];
    const added = rules.map((rule) => `${rule}\n`).join("");
    const met = r.entries.filter((e) => e.unstaged === "?" && isMet(e.path));
    ignored.set(added, met);
    r.entries = r.entries.filter((e) => !met.includes(e));
    return { rules, added, created: false, shownBy: null } satisfies Ignored;
  },

  ignore_folders(args) {
    const r = repoOrFail();
    const folders = args.folders as string[];
    const rules = folders.map((f) => `/${f}`);
    const added = rules.map((rule) => `${rule}\n`).join("");
    const met = r.entries.filter((e) => e.staged === "A" && folders.some((f) => e.path.startsWith(f)));
    ignored.set(added, met.map((e) => ({ ...e, staged: null, unstaged: "?" as const })));
    r.entries = r.entries.filter((e) => !met.includes(e));
    return { rules, added, created: false, shownBy: null } satisfies Ignored;
  },

  undo_ignore(args) {
    const r = repoOrFail();
    const added = str(args, "added");
    r.entries = [...r.entries, ...(ignored.get(added) ?? [])];
    ignored.delete(added);
    return null;
  },

  startable(args) {
    return projectsWithoutGit.get(str(args, "path")) ?? null;
  },

  clone_repo() {
    return { lacking: [], failed: null };
  },

  clone_progress() {
    return null;
  },

  cancel_clone() {
    return null;
  },

  start_repo(args) {
    projectsWithoutGit.delete(str(args, "path"));
    return [args.leaveOut && ".gitignore", args.protect && ".gitattributes"].filter(Boolean);
  },

  paths_like(args) {
    repoOrFail();
    const typed = str(args, "typed").toLowerCase();
    return ["Content/", "Content/Maps/", "Content/Maps/L_HeroLevel.umap", "Saved/"].filter(
      (p) => p.toLowerCase().startsWith(typed) && !p.slice(typed.length).replace(/\/$/, "").includes("/") && p.length > typed.length,
    );
  },

  fresh_copy() {
    repoOrFail();
    return {
      assets: ignoredList.rows.filter((r) => /\.(uasset|umap)$/.test(r.path)).map((r) => ({ path: r.example, source: ".gitignore", line: 12 })),
      assetCount: ignoredList.assets,
      plugins: ignoredList.rows.filter((r) => /\/Binaries\/$/.test(r.path)),
    };
  },

  rules_to_copy() {
    const there = repoFilesOf(repoOrFail()).texts;
    return {
      ignore: ["/Game/.vs/"].filter((l) => !there.gitignore?.includes(l)),
      attributes: ["*.umap filter=lfs diff=lfs merge=lfs -text lockable"].filter((l) => !there.gitattributes?.includes(l)),
    };
  },

  copy_rules(args) {
    const texts = repoFilesOf(repoOrFail()).texts;
    const add = (file: "gitignore" | "gitattributes", lines: string[]) => {
      const text = lines.map((l) => `${l}\n`).join("");
      const created = texts[file] === undefined;
      texts[file] = (texts[file] ?? "") + text;
      return { text, created };
    };
    return { ignore: add("gitignore", args.ignore as string[]), attributes: add("gitattributes", args.attributes as string[]) };
  },

  undo_copy_rules() {
    repoOrFail();
    return null;
  },

  check_rules() {
    repoOrFail();
    return ruleCheck;
  },

  remove_rule(args) {
    const f = repoFilesOf(repoOrFail());
    const before = f.texts.gitignore ?? "";
    const lines = before.split("\n");
    if (lines[(args.line as number) - 1] !== args.rule) fail("file_changed", ".gitignore was changed in the meantime, so Gate left it as it is.");
    lines.splice((args.line as number) - 1, 1);
    f.texts.gitignore = lines.join("\n");
    return { before, after: f.texts.gitignore };
  },

  undo_remove_rule(args) {
    repoFilesOf(repoOrFail()).texts.gitignore = str(args, "before");
    return null;
  },

  ignored_files() {
    repoOrFail();
    return ignoredList;
  },

  unprotected() {
    repoOrFail();
    return unprotectedTypes;
  },

  protect(args) {
    const f = repoFilesOf(repoOrFail());
    const added = (args.endings as string[]).map((e) => `*${e} filter=lfs diff=lfs merge=lfs -text lockable\n`).join("");
    const created = f.texts.gitattributes === undefined;
    f.texts.gitattributes = (f.texts.gitattributes ?? "") + added;
    unprotectedTypes = unprotectedTypes.filter((t) => !(args.endings as string[]).includes(t.ending));
    return { added, created };
  },

  undo_protect() {
    repoOrFail();
    return null;
  },

  undo_add_rules(args) {
    const f = repoFilesOf(repoOrFail());
    const added = str(args, "added");
    if (!f.texts.gitignore?.endsWith(added)) fail("file_changed", ".gitignore was changed in the meantime, so Gate left it as it is.");
    f.texts.gitignore = f.texts.gitignore!.slice(0, -added.length);
    return null;
  },

  staged_warnings() {
    const staged = repoOrFail().entries.filter((e) => e.staged !== null).map((e) => e.path);
    return warned.filter((w) => staged.some((p) => (w.kind === "unrealFolder" ? p.startsWith(w.path) : p === w.path)));
  },

  staged_secrets() {
    return repoOrFail()
      .entries.filter((e) => e.staged === "A" && /(^|\/)\.env$/.test(e.path))
      .map((e) => ({ path: e.path, secret: "name", line: null })) satisfies Suspect[];
  },

  preview_rules(args) {
    return previewOf(repoFilesOf(repoOrFail()), str(args, "text"));
  },

  why_ignored(args) {
    return why(repoFilesOf(repoOrFail()), checkPaths([str(args, "path")])[0]);
  },

  stop_tracking(args) {
    const f = repoFilesOf(repoOrFail());
    const paths = checkPaths(args.paths);
    f.tracked = f.tracked.filter((p) => !paths.includes(p));
    return null;
  },

  typed_message(args) {
    return clone(state.messages.get(str(args, "root")) ?? { summary: "", description: "" }) satisfies TypedMessage;
  },

  keep_merge_message(args) {
    repoOrFail();
    if (merging?.what === "merge") merging.typed = str(args, "message").trim() ? str(args, "message") : null;
    return null;
  },

  keep_message(args) {
    state.messages.set(str(args, "root"), clone(args!.message as TypedMessage));
    return null;
  },
};

/**
 * States of the Assets screen the fixture can be put in, in the preview with
 * `?assets=<case>`: a listing that never ends, one that fails, rules that a
 * local file overrides, a repository without rules, rules that match no file,
 * and file names that cannot be used.
 */
export type MockAssetsCase = "loading" | "error" | "overridden" | "nothing" | "nomatch" | "unlisted";

let assetsCase: MockAssetsCase | null = null;
let assetsLoaded: MockAssetList | null = null;
let assetsContent = "";
let assetsRevision = 0;
/** The first listing takes a moment in the preview so its loading state shows. */
const LIST_DELAY_MS = import.meta.env.MODE === "test" ? 0 : 900;

/** Puts the Assets list in one of its states (tests). */
export function mockAssetsCase(which: MockAssetsCase | null): void {
  assetsCase = which;
}

/**
 * States of the repository the game fixture can be opened in, in the preview
 * with `?git=<case>`:
 * - `detached`: a commit is checked out instead of a branch;
 * - `detached-commits`: the same with a commit that is on no branch (Switch);
 * - `new`: a branch without a commit;
 * - `conflicts`: two files with conflicts (Stage all);
 * - `merge`: the same two in a merge that is not finished (choose, abort, finish);
 * - `merge-deleted`: the same, and the server deleted the map;
 * - `rebase`: the same in a rebase from another program;
 * - `revert-stops`: a file was changed again after every commit (Revert);
 * - `switch-in-use`: every switch leaves files that another program holds open;
 * - `pull-in-use`: a pull stops half way, and once more until its files are gone;
 * - `switch-stopped`: a switch stopped earlier; its files lie beside own changes,
 *   one is staged (Commit), one may be somebody's work;
 * - `unfinished-unknown`: what a stopped operation left cannot be told;
 * - `no-upstream`: Pull finds no upstream;
 * - `nested`: Plugins/Water is a repository of its own (Stage file, Stage all);
 * - `no-lfs`: Git LFS has rules but is not set up (Changes, Settings);
 * - `unsupported`: ShafaqTools has SHA-256 ids and does not open.
 */
export type MockGitCase =
  | "diverged"
  | "diverged-both"
  | "diverged-name"
  | "diverged-choose"
  | "diverged-dirty"
  | "behind-dirty"
  | "detached"
  | "detached-commits"
  | "new"
  | "conflicts"
  | "merge"
  | "merge-deleted"
  | "rebase"
  | "revert-stops"
  | "switch-in-use"
  | "pull-in-use"
  | "switch-stopped"
  | "unfinished-unknown"
  | "no-upstream"
  | "nested"
  | "no-lfs"
  | "unsupported";

let gitCase: MockGitCase | null = null;
let pullStopped = false;
let warned: CommitWarning[] = [];
let unprotectedTypes: Unprotected[] = [];
const NOTHING_IGNORED: IgnoredFiles = { rows: [], rowCount: 0, files: 0, assets: 0 };
let ignoredList = NOTHING_IGNORED;
const projectsWithoutGit = new Map<string, Startable>();
const NO_FAULTS: RuleCheck = { rules: 1, faults: [], idle: [] };
let ruleCheck = NO_FAULTS;
let noIgnore: number | null = null;
const optimised = new WeakSet<object>();
let forgotten: RecentEntry[] = [];
let merging: Merging | null = null;
let lastCommit: { id: string; message: string; entries: ChangeEntry[] } | null = null;
let lfsSetUp = false;

/** Chooses the state the game fixture opens in next (tests). */
/** So many generated files show because an Unreal project has no `.gitignore`. */
export function mockNoIgnore(files: number | null): void {
  noIgnore = files;
}

let notArrived: string[] = [];
let notOnServer: string[] = [];
/** Assets that did not arrive, and those of them that the server lacks too. */
export function mockMissingAssets(missing: string[], lacking: string[] = []): void {
  notArrived = missing;
  notOnServer = lacking;
}

/** What `staged_warnings` says while the files are staged. */
export function mockStartable(path: string, found: Startable): void {
  projectsWithoutGit.set(path, found);
}

export function mockRuleCheck(check: RuleCheck): void {
  ruleCheck = check;
}

export function mockIgnored(list: IgnoredFiles): void {
  ignoredList = list;
}

/** What no rule of `.gitattributes` protects. */
export function mockUnprotected(types: Unprotected[]): void {
  unprotectedTypes = types;
}

export function mockWarnings(warnings: CommitWarning[]): void {
  warned = warnings;
}

export function mockGitCase(which: MockGitCase | null): void {
  gitCase = which;
}

function currentGitCase(): MockGitCase | null {
  return gitCase ?? (urlParam("git") as MockGitCase | null);
}

const NESTED = "Plugins/Water";
const IN_USE = Array.from(
  { length: 14 },
  (_, i) => `Content/Environment/Canyon/Rocks/Materials/MI_CanyonRock_Weathered_${String(i + 1).padStart(2, "0")}.uasset`,
);
const PULLED = [
  "Content/Maps/L_Forest.umap",
  "Content/Materials/M_Water.uasset",
  "Content/Blueprints/BP_Bridge.uasset",
  "Content/Audio/A_River.uasset",
];

/** Mirrors `update::name_files`: at most ten names. */
function nameFiles(files: string[]): string {
  const more = files.length > 10 ? ` and ${files.length - 10} more` : "";
  return files.slice(0, 10).map((f) => `\`${f}\``).join(", ") + more;
}

function enterGitCase(r: MockRepo, which: MockGitCase | null): void {
  pullStopped = false;
  lfsSetUp = false;
  const leaveBranch = (at: string | null) => {
    for (const b of r.branches) b.isHead = false;
    r.summary.branch = null;
    r.summary.detachedAt = at;
  };
  if (which === "detached") leaveBranch(r.history[2].id);
  else if (which === "detached-commits") {
    leaveBranch(r.history[2].id);
    r.entries = [];
    commitOnHead(r, "Try a darker cave");
  } else if (which === "new") {
    leaveBranch(null);
    r.summary.branch = "main";
    r.branches = [];
  } else if (which?.startsWith("diverged")) {
    const head = headBranch(r);
    if (head) head.behind = 3;
  } else if (which === "behind-dirty") {
    const head = headBranch(r);
    if (head) {
      head.ahead = 0;
      head.behind = 2;
    }
  } else if (which === "conflicts" || which === "merge" || which === "merge-deleted" || which === "rebase") {
    if (which !== "conflicts") {
      const what = which === "rebase" ? "rebase" : "merge";
      const message = "Merge origin/main into feature/hero-level";
      merging = what === "merge" ? { what, theirs: "origin/main", message, typed: null, solved: [] } : { what, theirs: "", message: "", typed: null, solved: [] };
    }
    const conflict = { conflicted: true, headOid: null, indexOid: null };
    const files = [
      entry("Config/DefaultGame.ini", null, null, false, conflict),
      entry("Content/Maps/L_Forest.umap", null, null, true, conflict),
    ];
    // Opened again, the fixture has them already: git lists a file once.
    r.entries = [...r.entries.filter((e) => !files.some((f) => f.path === e.path)), ...files];
  } else if (which === "nested") r.entries.push(entry(NESTED, null, "?", false));
  else if (which === "switch-stopped") {
    const files: AffectedFile[] = [
      { path: "Content/Maps/L_Forest.umap", state: "incoming", isNew: true },
      { path: "Content/Materials/M_Water.uasset", state: "previous", isNew: false },
      { path: "Content/Blueprints/BP_Bridge.uasset", state: "missing", isNew: false },
      { path: "Content/Audio/A_River.uasset", state: "unknown", isNew: false },
      { path: "Content/Materials/M_Sand.uasset", state: "previous", isNew: false },
    ];
    r.entries.unshift(
      entry(files[0].path, null, "?", true),
      entry(files[1].path, null, "M", true),
      entry(files[2].path, null, "D", true),
      entry(files[3].path, null, "M", true),
      entry(files[4].path, "M", null, true),
    );
    r.unfinished = { operation: "switch", files };
  } else if (which === "switch-in-use") r.entries = [];
  else if (which === "pull-in-use") {
    r.entries = [];
    headBranch(r)!.behind = 3;
  }
}

function urlParam(name: string): string | null {
  return typeof location === "undefined" ? null : new URLSearchParams(location.search).get(name);
}

const DELAY_MS = import.meta.env.MODE === "test" ? 0 : 40;

/** Every call the mock got, in order (tests inspect and clear it). `repo`: which open it is meant for. */
/** Descriptions of made-up commits by their title; the others have none. */
const descriptions: Record<string, string> = {
  "feat(level): hero door and lighting pass": "The door opens towards the stairs now.\n\n- warm light over the door\n- fewer shadows on the wall",
  "Merge PR 142: Archer AI patrol routes": Array.from({ length: 12 }, (_, i) => `Route ${i + 1} walked in the editor`).join("\n"),
};

export const mockCalls: { command: string; args: Record<string, unknown>; repo?: number }[] = [];

const holds = new Map<string, Promise<void>>();

/** fetch/pull/push take a while in the preview so progress and Cancel show. */
const NETWORK = new Set(["fetch", "pull", "push", "detect_default_branch"]);
const NETWORK_DELAY_MS = import.meta.env.MODE === "test" ? 0 : 1500;
/** What stops the network operation that runs in a repository. */
const networks = new Map<MockRepo, () => void>();

async function networkDelay(command: string, r: MockRepo): Promise<void> {
  if (networks.has(r)) fail("busy", "Another sync is running");
  try {
    const cancelled = await new Promise<boolean>((resolve) => {
      const t = setTimeout(() => resolve(false), NETWORK_DELAY_MS);
      networks.set(r, () => {
        clearTimeout(t);
        resolve(true);
      });
    });
    if (cancelled) {
      if (command === "pull") fail("interrupted", "pull was cancelled; the working tree may need a refresh");
      fail("cancelled", `${command} was cancelled`);
    }
  } finally {
    networks.delete(r);
  }
}
const answers = new Map<string, Promise<unknown>>();

/**
 * Takes the next call of `command` out of the backend's hands: it answers
 * with what the returned function gets, whatever is open by then (tests).
 */
export function answerMock(command: string): (value: unknown) => void {
  let give!: (value: unknown) => void;
  answers.set(command, new Promise((r) => (give = r)));
  return give;
}

const failures = new Map<string, { kind: string; message: string }>();

/** Makes `command` wait until the returned release is called (tests). */
export function holdMock(command: string): () => void {
  let release!: () => void;
  const held = new Promise<void>((r) => {
    release = () => {
      // A newer hold of the same command stays in place.
      if (holds.get(command) === held) holds.delete(command);
      r();
    };
  });
  holds.set(command, held);
  return release;
}

/** Makes the next call of `command` reject with `error` (tests). */
export function failMock(command: string, error: { kind: string; message: string }): void {
  failures.set(command, error);
}

/** A new file appears in the folder. */
export function mockAddFile(path: string): void {
  state.current?.entries.push(entry(path, null, "?", false));
}

/**
 * Edits a changed file again without changing its status letters, as a save
 * in an editor does (tests). `index: true` stages new content instead;
 * `head: true` moves HEAD's blob (a commit made elsewhere) and nothing else.
 */
export function mockEditFile(path: string, opts: { index?: boolean; head?: boolean } = {}): void {
  const e = state.current?.entries.find((x) => x.path === path);
  if (!e) throw new Error(`no mock change ${path}`);
  if (opts.head) e.headOid = mockOid();
  else if (opts.index) e.indexOid = mockOid();
  else {
    e.worktreeStamp = mockStamp();
    // Edited, a left-over file is the person's own.
    const left = state.current?.unfinished;
    if (left) left.files = left.files.filter((f) => f.path !== path);
  }
}

/** Empties the working-tree changes of the open fixture (tests). */
export function mockClean(): void {
  if (state.current) state.current.entries = [];
}

/**
 * Drops the mock-only lock data of the open fixture (`mockLocks`,
 * `lockOwner`), so screens render exactly what the Rust backend sends today.
 */
export function mockRealLocks(): void {
  const r = state.current;
  if (!r) return;
  if (!("kind" in r.lockRules)) delete r.lockRules.mockLocks;
  for (const e of r.entries) delete e.lockOwner;
}

/** A commit made outside the app (a terminal) on the head branch (tests). */
export function mockOutsideCommit(summary = "made in a terminal"): string {
  const r = state.current;
  if (!r) throw new Error("no mock repository open");
  return commitOnHead(r, summary);
}

/** A `git switch` made outside the app (tests). */
export function mockOutsideSwitch(name: string): void {
  const r = state.current;
  const target = r?.branches.find((b) => b.name === name);
  if (!r || !target) throw new Error(`no mock branch ${name}`);
  for (const b of r.branches) b.isHead = b === target;
  r.summary.branch = name;
  r.summary.detachedAt = null;
}

const repoChangedListeners = new Set<(generation: number) => void>();

/** `repo-changed` subscription of the mock backend. */
export function mockListenRepoChanged(handler: (generation: number) => void): () => void {
  repoChangedListeners.add(handler);
  return () => repoChangedListeners.delete(handler);
}

/** Emits `repo-changed` as the watcher of an open would (tests). */
export function mockEmitRepoChanged(generation = state.generation): void {
  for (const h of repoChangedListeners) h(generation);
}

const compareListeners = new Set<(generation: number) => void>();

export function mockListenCompareClosed(handler: (generation: number) => void): () => void {
  compareListeners.add(handler);
  return () => compareListeners.delete(handler);
}

/** The editor that was started is closed (tests). */
export function mockEmitCompareClosed(generation = state.generation): void {
  editorOpen = false;
  for (const h of compareListeners) h(generation);
}

const closingListeners = new Set<() => void>();

/** `window-closing` subscription of the mock backend. */
export function mockListenClosing(handler: () => void): () => void {
  closingListeners.add(handler);
  return () => closingListeners.delete(handler);
}

const dragListeners = new Set<(path: string | null, dropped: boolean) => void>();

export function mockListenDrag(handler: (path: string | null, dropped: boolean) => void): () => void {
  dragListeners.add(handler);
  return () => dragListeners.delete(handler);
}

/** Drags something over the window as the system would (tests). */
export function mockDrag(path: string | null, dropped = false): void {
  for (const h of dragListeners) h(path, dropped);
}

/** Emits `window-closing` as closing the window would (tests). */
export function mockEmitClosing(): void {
  for (const h of closingListeners) h();
}

/** Replaces the recents list (tests). */
export function mockSetRecents(recents: RecentEntry[]): void {
  state.recents = recents.map((r) => ({ ...r }));
}

/** Replaces the `tool_versions` answer (tests). */
export function mockToolVersions(tools: ToolVersions): void {
  state.tools = { ...tools };
}

/** Answers `command` like the Rust backend would. */
export async function mockInvoke(command: string, sent: Record<string, unknown>): Promise<unknown> {
  const { repo, ...args } = sent;
  mockCalls.push(repo === undefined ? { command, args } : { command, args, repo: repo as number });
  // Checked and taken before anything else; the rest goes on with this one.
  const held = NO_REPOSITORY.has(command) ? null : takeRepo(repo);
  const generation = command === "open_repo" ? ++lastGeneration : 0;
  const answer = answers.get(command);
  if (answer) {
    answers.delete(command);
    return answer;
  }
  const hold = holds.get(command);
  if (hold) await hold;
  const failure = failures.get(command);
  if (failure) {
    failures.delete(command);
    throw { ...failure };
  }
  if (DELAY_MS) await new Promise((r) => setTimeout(r, DELAY_MS));
  if (held && NETWORK.has(command)) await networkDelay(command, held);
  const handler = handlers[command];
  if (!handler) throw `command ${command} not found`;
  acting = held;
  try {
    return handler(generation ? { ...args, generation } : args);
  } finally {
    acting = null;
  }
}

/** Browser preview: opens the game fixture unless the URL has `?empty`. */
export function mockAutoOpenPath(): string | null {
  if (typeof location !== "undefined" && new URLSearchParams(location.search).has("empty")) return null;
  return MOCK_ROOT;
}

/** The browser has no folder dialog: "picking" opens the game fixture. */
export async function mockPickFolder(): Promise<string | null> {
  return MOCK_ROOT;
}
