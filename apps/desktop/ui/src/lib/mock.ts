// In-memory fixture backend used outside Tauri (browser preview, vitest).
// Data = the design canvas: ShafaqGame on feature/hero-level, 2 ahead, the
// 7 changes, Sara's lock as the "theirs" example (mock-only `lockOwner`).
// Rejections are plain `{kind, message}` objects, as Tauri delivers them.

import type {
  BranchView,
  ChangeEntry,
  FileDiff,
  HistoryRow,
  LockabilityState,
  RecentEntry,
  RepoSummary,
  StatusView,
} from "./types";

export const MOCK_ROOT = "D:\\Projects\\ShafaqGame";
export const MOCK_TOOLS_ROOT = "D:\\Projects\\ShafaqTools";
const MISSING_ROOT = "E:\\Archive\\PrototypeVR";

interface MockRepo {
  summary: Omit<RepoSummary, "watching" | "warnings">;
  entries: ChangeEntry[];
  lockability: LockabilityState;
  branches: BranchView[];
  history: HistoryRow[];
}

interface MockState {
  repos: Map<string, MockRepo>;
  recents: RecentEntry[];
  current: MockRepo | null;
  generation: number;
}

function entry(
  path: string,
  staged: ChangeEntry["staged"],
  unstaged: ChangeEntry["unstaged"],
  lockable: boolean,
  extra: Partial<ChangeEntry> = {},
): ChangeEntry {
  return { path, staged, unstaged, conflicted: false, renamedFrom: null, lockable, ...extra };
}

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

function historyRows(now: number): HistoryRow[] {
  const raw: [string, string, number, HistoryRow["refs"]][] = [
    ["feat(level): hero spawn and camera rails", "Ayoub Aldroubi", 1, [
      { name: "feature/hero-level", kind: "head" },
    ]],
    ["feat(level): blockout of the hero level", "Ayoub Aldroubi", 5, []],
    ["fix(ai): archer loses target behind cover", "Sara Haddad", 26, [
      { name: "main", kind: "local" },
      { name: "origin/main", kind: "remote" },
      { name: "origin/feature/hero-level", kind: "remote" },
    ]],
    ["chore(config): bump engine scalability defaults", "Omar Nasser", 49, []],
    ["feat(materials): stone and moss master material", "Lina Odeh", 73, [{ name: "v0.3", kind: "tag" }]],
    ["docs: level design notes", "Sara Haddad", 97, []],
  ];
  return raw.map(([summary, authorName, hoursAgo, refs], i) => {
    const id = hex(i + 1);
    return {
      id,
      shortId: id.slice(0, 7),
      parents: i + 1 < raw.length ? [hex(i + 2)] : [],
      summary,
      authorName,
      time: now - hoursAgo * HOUR,
      refs,
      graph: { column: 0, parentColumns: i + 1 < raw.length ? [0] : [], width: 1 },
    };
  });
}

function fixture(): MockState {
  const now = Math.floor(Date.now() / 1000);
  const game: MockRepo = {
    summary: {
      root: MOCK_ROOT,
      name: "ShafaqGame",
      branch: "feature/hero-level",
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
      { name: "feature/archer-ai", upstream: "origin/feature/archer-ai", ahead: 0, behind: 3, isHead: false },
      { name: "feature/hero-level", upstream: "origin/feature/hero-level", ahead: 2, behind: 0, isHead: true },
      { name: "main", upstream: "origin/main", ahead: 0, behind: 0, isHead: false },
    ],
    history: historyRows(now),
  };
  const tools: MockRepo = {
    summary: {
      root: MOCK_TOOLS_ROOT,
      name: "ShafaqTools",
      branch: "main",
      remote: "https://dev.azure.com/shafaq/ShafaqTools/_git/ShafaqTools",
      defaultBranch: null,
    },
    entries: [entry("README.md", null, "M", false)],
    lockability: {
      state: "unavailable",
      kind: "no_default_branch",
      message: "origin/HEAD is not set, so the default branch is unknown",
    },
    branches: [{ name: "main", upstream: null, ahead: 0, behind: 0, isHead: true }],
    history: historyRows(now).slice(3),
  };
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
  };
}

let state: MockState = fixture();

/** Restores the fixture (tests). */
export function resetMock(): void {
  state = fixture();
  mockCalls.length = 0;
  holds.clear();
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

function fail(kind: string, message: string): never {
  throw { kind, message };
}

function repoOrFail(): MockRepo {
  if (!state.current) fail("no_repository", "No repository is open");
  return state.current;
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

function headBranch(r: MockRepo): BranchView | undefined {
  return r.branches.find((b) => b.isHead);
}

const handlers: Record<string, (args: Record<string, unknown>) => unknown> = {
  open_repo(args) {
    const path = str(args, "path").replace(/[\\/]+$/, "");
    const r = [...state.repos.values()].find(
      (x) => x.summary.root.toLowerCase() === path.toLowerCase() || path.toLowerCase().startsWith(x.summary.root.toLowerCase() + "\\"),
    );
    if (!r) fail("not_a_repository", `not a git repository: ${path}`);
    state.current = r;
    state.generation++;
    const now = Math.floor(Date.now() / 1000);
    state.recents = [
      { path: r.summary.root, name: r.summary.name, lastOpened: now, exists: true },
      ...state.recents.filter((x) => x.path.toLowerCase() !== r.summary.root.toLowerCase()),
    ];
    return { ...clone(r.summary), watching: true, warnings: [] } satisfies RepoSummary;
  },

  recent_repos() {
    return clone(state.recents);
  },

  get_status() {
    const r = repoOrFail();
    const view: StatusView = {
      root: r.summary.root,
      generation: state.generation,
      entries: clone(r.entries),
      lockability: clone(r.lockability),
    };
    return view;
  },

  stage_paths(args) {
    const r = repoOrFail();
    for (const p of checkPaths(args.paths)) {
      const e = r.entries.find((x) => x.path === p);
      if (!e || !e.unstaged) continue;
      if (e.unstaged === "?") e.staged = "A";
      else if (e.unstaged === "D") e.staged = "D";
      else e.staged = e.staged === "A" ? "A" : e.unstaged;
      e.unstaged = null;
    }
    return null;
  },

  unstage_paths(args) {
    const r = repoOrFail();
    for (const p of checkPaths(args.paths)) {
      const e = r.entries.find((x) => x.path === p);
      if (!e || !e.staged) continue;
      if (e.staged === "A") e.unstaged = "?";
      else e.unstaged = e.unstaged ?? e.staged;
      e.staged = null;
    }
    return null;
  },

  discard_paths(args) {
    const r = repoOrFail();
    const paths = checkPaths(args.paths);
    const targets = r.entries.filter((e) => paths.includes(e.path));
    const untracked = targets.find((e) => e.unstaged === "?");
    if (untracked) {
      fail("untracked_discard", `refusing to discard untracked file \`${untracked.path}\``);
    }
    for (const e of targets) e.unstaged = null;
    r.entries = r.entries.filter((e) => e.staged || e.unstaged);
    return null;
  },

  commit(args) {
    const r = repoOrFail();
    const message = str(args, "message");
    if (!message.trim()) fail("invalid_input", "commit message is empty");
    if (!r.entries.some((e) => e.staged)) fail("process", "nothing to commit");
    for (const e of r.entries) e.staged = null;
    r.entries = r.entries.filter((e) => e.unstaged);
    const head = headBranch(r);
    if (head) head.ahead++;
    const id = hex(Date.now() % 1_000_000);
    const top = r.history[0];
    r.history.unshift({
      id,
      shortId: id.slice(0, 7),
      parents: top ? [top.id] : [],
      summary: message.split("\n")[0],
      authorName: "Ayoub Aldroubi",
      time: Math.floor(Date.now() / 1000),
      refs: head ? [{ name: head.name, kind: "head" }] : [],
      graph: { column: 0, parentColumns: top ? [0] : [], width: 1 },
    });
    if (top) top.refs = top.refs.filter((x) => x.kind !== "head");
    return id;
  },

  file_diff(args) {
    repoOrFail();
    const path = str(args, "path");
    const kind = DIFFS[path] ?? {
      type: "text",
      truncated: false,
      hunks: [],
    };
    return { path, kind: clone(kind) } satisfies FileDiff;
  },

  list_branches() {
    return clone(repoOrFail().branches);
  },

  create_branch(args) {
    const r = repoOrFail();
    const name = str(args, "name");
    if (!/^[\w./-]+$/.test(name) || name.endsWith("/") || name.includes("..")) {
      fail("invalid_ref_name", `\`${name}\` is not a valid branch name`);
    }
    if (r.branches.some((b) => b.name === name)) fail("process", `a branch named '${name}' already exists`);
    r.branches.push({ name, upstream: null, ahead: 0, behind: 0, isHead: false });
    r.branches.sort((a, b) => a.name.localeCompare(b.name));
    return null;
  },

  switch_branch(args) {
    const r = repoOrFail();
    const name = str(args, "name");
    if (r.entries.some((e) => e.unstaged && e.unstaged !== "?") || r.entries.some((e) => e.staged)) {
      fail("dirty_worktree", "commit or discard your changes before switching branches");
    }
    const target = r.branches.find((b) => b.name === name);
    if (!target) fail("process", `pathspec '${name}' did not match any branch`);
    for (const b of r.branches) b.isHead = b === target;
    r.summary.branch = name;
    return null;
  },

  delete_branch(args) {
    const r = repoOrFail();
    const name = str(args, "name");
    const b = r.branches.find((x) => x.name === name);
    if (!b) fail("process", `branch '${name}' not found`);
    if (b.isHead) fail("process", `cannot delete branch '${name}' checked out`);
    r.branches = r.branches.filter((x) => x !== b);
    return null;
  },

  fetch() {
    repoOrFail();
    return null;
  },

  pull() {
    const r = repoOrFail();
    const head = headBranch(r);
    if (head) head.behind = 0;
    return null;
  },

  push(args) {
    const r = repoOrFail();
    const name = str(args, "branch");
    const b = r.branches.find((x) => x.name === name);
    if (!b) fail("process", `src refspec ${name} does not match any`);
    if (b.behind > 0) fail("rejected_non_fast_forward", "the remote has commits you do not have; pull first");
    b.ahead = 0;
    if (!b.upstream && args.setUpstream === true) b.upstream = `origin/${name}`;
    return null;
  },

  cancel_network() {
    repoOrFail();
    return null;
  },

  history_page(args) {
    const r = repoOrFail();
    const skip = Number(args.skip ?? 0);
    const limit = Math.min(Number(args.limit ?? 100), 1000);
    const rows = r.history.slice(skip, skip + limit);
    return { rows: clone(rows), hasMore: skip + limit < r.history.length };
  },
};

const DELAY_MS = import.meta.env.MODE === "test" ? 0 : 40;

/** Every call the mock answered, in order (tests inspect and clear it). */
export const mockCalls: { command: string; args: Record<string, unknown> }[] = [];

const holds = new Map<string, Promise<void>>();

/** Makes `command` wait until the returned release is called (tests). */
export function holdMock(command: string): () => void {
  let release!: () => void;
  holds.set(
    command,
    new Promise<void>((r) => {
      release = () => {
        holds.delete(command);
        r();
      };
    }),
  );
  return release;
}

/** Answers `command` like the Rust backend would. */
export async function mockInvoke(command: string, args: Record<string, unknown>): Promise<unknown> {
  mockCalls.push({ command, args });
  const hold = holds.get(command);
  if (hold) await hold;
  if (DELAY_MS) await new Promise((r) => setTimeout(r, DELAY_MS));
  const handler = handlers[command];
  if (!handler) throw `command ${command} not found`;
  return handler(args);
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
