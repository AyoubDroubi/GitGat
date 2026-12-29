// Mirrors of the Rust IPC types (apps/desktop/src-tauri/src/api/*.rs and
// barrage-git FileDiff), field for field, camelCase as serde sends them.

/** Error shape of every rejected command and of `RepoSummary.warnings`. */
export interface ApiErrorData {
  kind: string;
  message: string;
  /** Every file it is about, where the backend knows them; the message names only some. */
  files?: AffectedFile[];
}

/** What is known about the content of a file, see `FileState` in barrage-git. */
export type FileState =
  /** Exactly the version from before the switch or pull. */
  | "previous"
  /** Exactly the version it brings. */
  | "incoming"
  /** Removed; the new version was not written. */
  | "missing"
  /** Neither: half written, or a person's own work. */
  | "unknown"
  /** Unchanged, but another program holds it open. */
  | "inUse"
  /** The error is about it; nothing is said about its content. */
  | "named";

export interface AffectedFile {
  path: string;
  state: FileState;
  /** Not in the checked-out commit: put right by deleting it, not by restoring it. */
  isNew: boolean;
  /** A commit would take it: it has to be unstaged before it can be put right. */
  staged?: boolean;
}

/** What a switch or pull that did not finish left in the folder. */
export interface Unfinished {
  operation: string;
  /** Can be empty while `indexLockLeft` is set. */
  files: AffectedFile[];
  /** It was killed and left `index.lock`: git refuses every change until that is removed. */
  indexLockLeft?: boolean;
}

// ---- repo.rs -------------------------------------------------------------

export interface RepoSummary {
  /** Which open this is: never given out twice, not even for the same folder. */
  generation: number;
  root: string;
  name: string;
  /** The checked-out branch, also one without a commit yet. */
  branch: string | null;
  /** Commit id when HEAD is detached (`branch` is null then). */
  detachedAt: string | null;
  remote: string | null;
  defaultBranch: string | null;
  watching: boolean;
  /** Non-fatal problems: kinds lfs_config, ignore_scan, recents, watch. */
  warnings: ApiErrorData[];
}

/** What a discard did. With `failed`, some files are as they were. */
export interface DiscardResult {
  /** What `undo_discard` can bring back. */
  discarded: { id: string; files: number } | null;
  failed: ApiErrorData | null;
}

/** How a pull past open changes ended. */
export interface PullResult {
  /** Files whose version of the person is not back in the folder, but kept. */
  notBack: string[];
  /** Set when the pull itself failed. */
  failed: ApiErrorData | null;
}

/** A merge with conflicts, or what another program began. */
export interface Merging {
  what: "merge" | "rebase" | "cherry_pick" | "revert";
  /** The branch or commit that comes in; empty except in a merge. */
  theirs: string;
  message: string;
  /** What the person made of it so far; null when it was not changed. */
  typed: string | null;
  /** Conflicts that are solved: another choice is still possible. */
  solved: string[];
}

export interface FileVersion {
  /** null: this side deleted the file. */
  size: number | null;
  authorName: string;
  time: number;
}

export interface MergeVersions {
  mine: FileVersion;
  theirs: FileVersion;
}

/** A staged version that staging again replaced. Only handed back, for Undo. */
export interface Replaced {
  path: string;
  before: string;
  now: string | null;
}

/** What `stage_all` did not stage. */
export interface LeftOut {
  conflicts: string[];
  /** Folders that are repositories of their own. */
  nested: string[];
  /** Files a switch or pull that did not finish left. */
  leftOver: string[];
  replaced: Replaced[];
}

/** What is checked out (`head`): a branch, or a commit without one. */
export type HeadView = Pick<RepoSummary, "branch" | "detachedAt">;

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
  /** The level that the file is a part of. */
  level?: string | null;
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
  /** Files should go to Git LFS, but git has no filter for it. */
  lfsMissing: boolean;
  /** What a switch or pull that did not finish left among `entries`. */
  unfinished: Unfinished | null;
  /** Why that could not be told. */
  unfinishedError: string | null;
  merging: Merging | null;
}

// ---- barrage-git diff.rs -------------------------------------------------

export type LineKind = "context" | "added" | "deleted" | "noNewline";

export interface DiffLine {
  kind: LineKind;
  oldNo: number | null;
  newNo: number | null;
  text: string;
}

export type LinesTo = "stage" | "unstage" | "discard";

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

/** What a push would send at most (`push_size`). */
export interface PushSize {
  commits: number;
  files: number;
  bytes: number;
  /** Versions whose size is not known here: `bytes` lacks them. */
  unmeasured: number;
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

/** A commit of a search, or of the history of one file. */
export interface FoundCommit {
  id: string;
  shortId: string;
  parents: string[];
  summary: string;
  authorName: string;
  /** Committer time, unix seconds. */
  time: number;
  /** The name of the file in this commit, in the history of one file. */
  path: string | null;
}

export interface SearchPage {
  commits: FoundCommit[];
  /** Commits looked at, those of the parts before included. */
  looked: number;
  done: boolean;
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

/** What a combine will do (`combine_preview`). Nothing has changed yet. */
export interface CombineView {
  branch: string;
  upstream: string;
  /** The two commits this is about; `combine` wants them back. */
  ours: string;
  theirs: string;
  oursCount: number;
  theirsCount: number;
  /** The newest commits that come, at most 50. */
  commits: { id: string; summary: string; authorName: string; time: number }[];
  /** Files that change in the folder. */
  files: string[];
  /**
   * Changed on both sides: Gate does not combine then. With `yours` the two
   * are one file only for Windows, and that is how it is written here.
   */
  both: { path: string; yours: string | null; authorName: string; time: number }[];
  /** `combine` can do it with a chosen version for each of `both`. */
  choosable: boolean;
  /** Files with open changes that would have to change as well. */
  inTheWay: CombineView["both"];
}

/** A discard that is still kept (`kept`). */
export interface Kept {
  id: string;
  /** Milliseconds since 1970. */
  time: number;
  files: string[];
}

/** A deleted branch or tag, or a commit that was taken back (`kept_commits`). */
export interface KeptCommit {
  id: string;
  time: number;
  /** The deleted branch. Without it and `tag`: a commit that was taken back. */
  branch: string | null;
  tag: string | null;
  commit: string;
  summary: string;
}

/** `list_tags`, the newest first. */
export interface Tag {
  name: string;
  /** The commit it stands at. */
  commit: string;
  /** Unix seconds. */
  time: number;
  /** First line of its message, or of the commit's. */
  summary: string;
}

/** A local branch that the server's default branch holds all of (`merged_branches`). */
export interface MergedBranch {
  name: string;
  /** Of its last commit, unix seconds. */
  time: number;
}

/** What a revert will do (`revert_preview`). Nothing has changed yet. */
export interface RevertView {
  summary: string;
  /** The last commit this is about; `revert` wants it back. */
  head: string;
  files: string[];
  /** Changed again after the commit: Gate does not revert then. */
  since: CombineView["both"];
  /** Files with changes that are not committed. */
  inTheWay: string[];
}

export interface HistoryPage {
  rows: HistoryRow[];
  hasMore: boolean;
  /** Fingerprint of the branch tips and HEAD; a change means "reload from the top". */
  tipsSignature: string;
}

// ---- assets.rs -----------------------------------------------------------

/** What a file is, by its name only; it never decides whether it is protected. */
export type AssetKind =
  | "level"
  | "levelActor"
  | "blueprint"
  | "widget"
  | "material"
  | "texture"
  | "mesh"
  | "animation"
  | "effect"
  | "sound"
  | "data"
  | "asset"
  | "file";

export interface AssetsSummary {
  generation: number;
  /** Changes whenever a page could look different. */
  revision: number;
  /** Branch the rules and files come from, e.g. `origin/main`. */
  source: string;
  /** Tree id of that branch. */
  tree: string;
  /** Protected files, without any filter. */
  total: number;
  /** Names Barrage can't use, so nobody knows whether they are protected (at most 100). */
  unlisted: string[];
  unlistedTotal: number;
}

export type AssetSort = "path" | "name" | "kind" | "size" | "change";

export interface AssetQuery {
  search: string;
  /** All kinds when null. */
  kind: AssetKind | null;
  /** Only files below this folder; everything when empty. */
  folder: string;
  /** Only files with a local change. */
  changed: boolean;
  /** Levels whose actors are listed one by one ("" = level not known). */
  expanded: string[];
  /** `path`: folder by folder. A level keeps its actors below it. */
  sort: AssetSort;
  descending: boolean;
  /** Mock-only, see `MockLock`. */
  lock?: LockFilter;
}

/** Mock-only until Barrage Keeper is linked. */
export type LockFilter = "all" | "mine" | "theirs" | "free";

export interface LocalChange {
  /** `U` = conflicted. */
  status: UnstagedLetter | "U";
  staged: boolean;
  unstaged: boolean;
}

/** Actors of one level that match the filter. */
export interface LevelActors {
  count: number;
  changed: number;
  expanded: boolean;
}

export interface AssetFileRow {
  type: "asset";
  path: string;
  kind: AssetKind;
  /** Real size (behind the LFS pointer); null when it can't be known without a download. */
  size: number | null;
  /** Not on the default branch yet. */
  isNew: boolean;
  change: LocalChange | null;
  /** Shown below the level it belongs to. */
  nested: boolean;
  /** For a level: its actors, when any match. */
  actors: LevelActors | null;
  /** Mock-only; absent = nobody holds it. */
  lock?: MockLock;
}

/** Actors of a level that is itself not in the filtered list. */
export interface AssetGroupRow {
  type: "group";
  /** Null when the level is not known. */
  level: string | null;
  actors: LevelActors;
}

export type AssetRow = AssetFileRow | AssetGroupRow;

/** What each filter would give, counted with the others applied. */
export interface AssetFacets {
  kinds: Partial<Record<AssetKind, number>>;
  changed: number;
  /** Folders directly below the chosen one (at most 200). */
  folders: { name: string; count: number }[];
  folderTotal: number;
  /** Mock-only. */
  locks?: Record<Exclude<LockFilter, "all">, number>;
}

export interface AssetsPage {
  revision: number;
  offset: number;
  /** Rows of the filtered list with groups folded as asked. */
  totalRows: number;
  /** Files that match, folded or not. */
  matches: number;
  rows: AssetRow[];
  facets: AssetFacets | null;
}

/** Which side of a change a selection refers to. */
export type Side = "staged" | "unstaged";

// ---- settings.rs ---------------------------------------------------------

/**
 * A lock as Barrage Keeper will report it. MOCK-ONLY in Plan 3a: Rust never
 * sends it; the fixture backend sets it so the lock design of Assets (mine,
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
  /** Further `.gitattributes` files of that branch, whose rules are not in `patterns`. */
  nested: string[];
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

/** A commit message that is being written. */
/** What helps with a commit (`commit_help`). */
export interface CommitHelp {
  /** `null`: git does not know it yet, and refuses to commit. */
  name: string | null;
  email: string | null;
  /** The person's own last messages, whole, the latest first. */
  messages: string[];
  template: string | null;
}

export interface TypedMessage {
  summary: string;
  description: string;
}

export type RepoFileId =
  | "gitignore"
  | "gitattributes"
  | "editorconfig"
  | "readme"
  | "license"
  | "contributing"
  | "codeowners"
  | "gitmodules"
  | "lfsconfig"
  | "mailmap"
  | "blameIgnoreRevs";

/** `utf16`: git reads no rule in it. `wrongName`: a name that git does not read. */
export type RepoFileState = "missing" | "found" | "utf16" | "wrongName" | "notAFile";

export interface RepoFileView {
  id: RepoFileId;
  /** The name that is created. */
  name: string;
  state: RepoFileState;
  /** How it is called on the disk. */
  foundName: string | null;
}

export interface RepoFilesView {
  files: RepoFileView[];
  /** Folders with a `.uproject`; "" is the root. */
  projects: string[];
  /** In Git although a rule ignores them. */
  trackedIgnored: string[];
  /** What the repository looks like: the kind to suggest first. */
  kind: IgnoreKind;
  /** Usual rules for this kind that an existing `.gitignore` does not have. */
  missingRules: string[];
  /** Usual rules that are not offered: the line `keeps` (with `!`) keeps what the rule would hide. */
  leftOutRules: { rule: string; keeps: string }[];
  /** Rules that hide files only on this computer. */
  ownRules: string[];
}

export type LicenceId = "mit" | "apache2" | "gpl3";

/** What `remove_recent` forgot, for its Undo. */
export interface RemovedRecent {
  path: string;
  lastOpened: number;
  summary: string;
  description: string;
}

/** How a file was made readable for Git, for its Undo. */
export type Repair = { kind: "renamed"; from: string } | { kind: "recoded"; big_endian: boolean };

/** A folder that is ignored as a whole, with `/` at its end, or one file. */
export interface IgnoredRow {
  path: string;
  example: string;
  files: number;
}

export interface IgnoredFiles {
  /** At most 500; the numbers are always whole. */
  rows: IgnoredRow[];
  rowCount: number;
  files: number;
  /** Assets of Unreal in a `Content` folder. */
  assets: number;
}

export type RuleFault = { line: number; rule: string } & (
  | { kind: "same"; asLine: number }
  | { kind: "cancelled"; by: number; with: string }
  | { kind: "folderIgnored"; folder: string }
);

export interface RuleCheck {
  rules: number;
  faults: RuleFault[];
  /** They hide nothing now, which is no mistake. */
  idle: string[];
}

/** The whole `.gitignore` before and after a line was taken out, for Undo. */
export interface RemovedRule {
  before: string;
  after: string;
}

/** Ignored files that the project may need. */
export interface FreshCopy {
  /** At most 100; `assetCount` is always whole. */
  assets: { path: string; source: string; line: number }[];
  assetCount: number;
  plugins: IgnoredRow[];
}

export interface RuleLines {
  ignore: string[];
  attributes: string[];
}

type AddedRules = { text: string; created: boolean };

/** What `copyRules` wrote, for its Undo. */
export interface CopiedRules {
  ignore: AddedRules;
  attributes: AddedRules;
}

/** An Unreal project without Git. Files that are there stay as they are. */
export interface Startable {
  hasIgnore: boolean;
  hasAttributes: boolean;
}

/** Files of one type that no rule sends to LFS. */
export interface Unprotected {
  /** With its dot. */
  ending: string;
  files: number;
  bytes: number;
  /** So many of them are in Git already, as they are. */
  inGit: number;
}

/** What `protect` wrote, for its Undo. */
export interface Protected {
  added: string;
  created: boolean;
}

/** What the person may regret about the staged files. */
export type CommitWarning =
  | { kind: "large"; path: string; bytes: number }
  /** A folder that Unreal makes itself, with a `/` at its end. */
  | { kind: "unrealFolder"; path: string; files: number }
  | { kind: "conflictSigns"; path: string; line: number }
  | { kind: "lineEndings"; path: string }
  /** The staged rules protect fewer files than before. */
  | { kind: "unprotected"; path: string; types: string[]; files: number };

/** A staged file that looks as if it holds a password. */
export interface Suspect {
  path: string;
  secret: "name" | "privateKey" | "token" | "password";
  line: number | null;
}

export type IgnoreKind = "unreal" | "dotnet" | "node" | "rust" | "unity" | "empty";

export interface SuggestOptions {
  kind: IgnoreKind;
  pluginPrograms: boolean;
  bakedLighting: boolean;
}

/** At most the first 100 paths, and how many there are in all. */
export interface Met {
  total: number;
  paths: string[];
}

/** What rules would match before they are written. */
export interface RulePreview {
  /** Not in Git: they would be hidden. */
  hidden: Met;
  /** In Git: the rules do nothing for them. */
  tracked: Met;
}

/** What the menu of a new file ignores: itself, all with its ending, or its folder. */
export type IgnoreTarget = "file" | "kind" | "folder";

export interface IgnoreRule {
  source: string;
  line: number;
  pattern: string;
  ignores: boolean;
}

/** What `ignore` wrote. */
export interface Ignored {
  rules: string[];
  /** These two go back to `undo_ignore`. */
  added: string;
  created: boolean;
  /** The rule that still shows one of the files. */
  shownBy: IgnoreRule | null;
}

export interface IgnoreReason {
  rule: IgnoreRule | null;
  tracked: boolean;
}

/** How far the running pull, push or switch is. */
export interface SyncProgress {
  step: "preparing" | "receiving" | "receivingAssets" | "sending" | "sendingAssets" | "unpacking" | "files";
  percent: number | null;
  /** Objects or files. */
  done: number;
  total: number | null;
  /** Transferred so far. */
  bytes: number | null;
}

/** What a clone that is there lacks (`clone_repo`). */
export interface Cloned {
  /** Files of LFS that the server does not have either. */
  lacking: string[];
  /** Why the files of LFS did not all arrive. */
  failed: ApiErrorData | null;
}

/** One version of a picture (`read_picture`). */
export type PictureView =
  /** This version has no such file. */
  | { state: "none" }
  | { state: "here"; data: string; size: number }
  /** Git LFS has not downloaded it. */
  | { state: "notHere"; size: number }
  | { state: "tooLarge"; size: number }
  | { state: "other"; size: number };

/** A file at a place: `folder`, `index`, `HEAD` or a commit id, with `^` for the one before. */
export interface PictureAt {
  path: string;
  at: string;
}

/** A protected file that somebody changed on another branch (`changed_elsewhere`). */
export interface Elsewhere {
  path: string;
  branch: string;
  /** It is on the default branch. */
  newer: boolean;
  commit: string;
  author: string;
  /** Unix seconds. */
  time: number;
}

/** Which two versions of an asset are compared. */
export type CompareTarget = { type: "unstaged" | "staged"; path: string } | { type: "commit"; id: string; path: string };

/** What a comparison needs. `download`: bytes that Git LFS has to get first. */
export interface CompareCheck {
  engine: string;
  download: number | null;
}

export interface Engine {
  version: string;
  folder: string;
  /** The person added it, and can take it out again. */
  added: boolean;
}
