// Mirrors of the Rust IPC types (apps/desktop/src-tauri/src/api/*.rs and
// barrage-git FileDiff), field for field, camelCase as serde sends them.

/** Error shape of every rejected command and of `RepoSummary.warnings`. */
export interface ApiErrorData {
  kind: string;
  message: string;
}

// ---- repo.rs -------------------------------------------------------------

export interface RepoSummary {
  root: string;
  name: string;
  branch: string | null;
  remote: string | null;
  defaultBranch: string | null;
  watching: boolean;
  /** Non-fatal problems: kinds lfs_config, ignore_scan, recents, watch. */
  warnings: ApiErrorData[];
}

export interface RecentEntry {
  path: string;
  name: string;
  /** Unix seconds. */
  lastOpened: number;
  /** `false` when the folder no longer exists on disk. */
  exists: boolean;
}

// ---- changes.rs ----------------------------------------------------------

/** Index side letters. */
export type StagedLetter = "A" | "M" | "D" | "R" | "C" | "T";
/** Worktree side letters; `?` = untracked. */
export type UnstagedLetter = StagedLetter | "?";

/**
 * Lock held by a teammate. MOCK-ONLY in Plan 3a: Rust never sends it; the
 * mock backend sets it on one fixture file so the "theirs" states can be
 * shown before the lock service exists (Plan 5).
 */
export interface MockLockOwner {
  name: string;
  /** Short age label, e.g. "2h". */
  age: string;
}

export interface ChangeEntry {
  /** '/'-separated display path. */
  path: string;
  staged: StagedLetter | null;
  unstaged: UnstagedLetter | null;
  conflicted: boolean;
  renamedFrom: string | null;
  /** Always false while lockability is unavailable. */
  lockable: boolean;
  /** Blob id in HEAD (porcelain v2 `hH`); null for untracked, conflicted, or new in the index. */
  headOid: string | null;
  /** Blob id of the index entry; null for untracked and conflicted entries. */
  indexOid: string | null;
  /** "<mtime ns>:<size>" of the working-tree file; null when it is missing. */
  worktreeStamp: string | null;
  /** Mock-only, see `MockLockOwner`. */
  lockOwner?: MockLockOwner;
}

export type LockabilityState =
  | { state: "ok" }
  | { state: "unavailable"; kind: string; message: string };

export interface StatusView {
  /** Canonical root the view belongs to. */
  root: string;
  /** Open counter; a view older than the current one is stale. */
  generation: number;
  entries: ChangeEntry[];
  lockability: LockabilityState;
}

// ---- barrage-git diff.rs -------------------------------------------------

export type LineKind = "context" | "added" | "deleted" | "noNewline";

export interface DiffLine {
  kind: LineKind;
  oldNo: number | null;
  newNo: number | null;
  text: string;
}

export interface Hunk {
  header: string;
  oldStart: number;
  newStart: number;
  lines: DiffLine[];
}

export type DiffKind =
  | { type: "text"; hunks: Hunk[]; truncated: boolean }
  | { type: "binary"; oldSize: number | null; newSize: number | null; isLfs: boolean };

export interface FileDiff {
  path: string;
  kind: DiffKind;
}

// ---- branches.rs ---------------------------------------------------------

export interface BranchView {
  name: string;
  upstream: string | null;
  ahead: number;
  behind: number;
  isHead: boolean;
  /** The upstream was deleted on the remote (`upstream` keeps its name). */
  gone: boolean;
  /** First line of the tip commit's message. */
  tipSummary: string | null;
}

/** A remote-tracking branch (`list_remote_branches`). */
export interface RemoteBranchView {
  /** `origin/feature/x`. */
  name: string;
  /** Commit id of the tip. */
  target: string;
  /** First line of the tip message. */
  summary: string;
  authorName: string;
  /** Committer time of the tip, unix seconds. */
  time: number;
}

// ---- history.rs ----------------------------------------------------------

export type RefKind = "head" | "local" | "remote" | "tag";

export interface RefLabel {
  name: string;
  kind: RefKind;
}

export interface GraphView {
  column: number;
  parentColumns: number[];
  width: number;
}

export interface HistoryRow {
  id: string;
  shortId: string;
  parents: string[];
  summary: string;
  authorName: string;
  /** Committer time, unix seconds. */
  time: number;
  refs: RefLabel[];
  graph: GraphView;
}

/** One file a commit changed (`commit_files`). */
export interface CommitFile {
  path: string;
  status: "A" | "M" | "D" | "R" | "C" | "T";
  renamedFrom: string | null;
}

export interface CommitFiles {
  files: CommitFile[];
  /** More than 2,000 files changed; the rest were dropped. */
  truncated: boolean;
}

export interface HistoryPage {
  rows: HistoryRow[];
  hasMore: boolean;
  /** Fingerprint of the branch tips and HEAD; a change means "reload from the top". */
  tipsSignature: string;
}

/** Which side of a change a selection refers to. */
export type Side = "staged" | "unstaged";

// ---- settings.rs ---------------------------------------------------------

/**
 * A lock as Barrage Keeper will report it. MOCK-ONLY in Plan 3a: Rust never
 * sends it; the fixture backend sets it so the full Locks design (mine,
 * theirs, stale) can be reviewed before the lock service exists.
 */
export interface MockLock {
  path: string;
  /** `null` = held by you. */
  owner: string | null;
  /** Short age label, e.g. "3h". */
  age: string;
  stale: boolean;
  /** The file is new on your branch (not in the default branch yet). */
  newFile?: boolean;
}

export interface LockRules {
  /** Root `.gitattributes` patterns of the default branch that set `lockable`. */
  patterns: string[];
  /** Branch the rules were read from, e.g. `origin/main`. */
  source: string;
  /** Mock-only, see `MockLock`. */
  mockLocks?: MockLock[];
}

export interface ToolVersions {
  /** `null` when git is not installed. */
  git: string | null;
  /** `null` when git-lfs is not installed. */
  gitLfs: string | null;
}

/** Keys the backend accepts in `get_setting` / `set_setting`. */
export type SettingKey = "theme";
export type Theme = "dark" | "light";
