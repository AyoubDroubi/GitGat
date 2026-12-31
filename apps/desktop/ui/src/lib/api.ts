// The only module that talks to the backend. Inside Tauri every function is
// an `invoke` of the command of the same name; in a plain browser (preview,
// tests) the fixture backend in mock.ts answers instead.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type {
  CompareCheck,
  CompareTarget,
  Engine,
  CombineView,
  Ignored,
  IgnoreReason,
  IgnoreTarget,
  LicenceId,
  RepoFileId,
  RepoFilesView,
  Replaced,
  RulePreview,
  SuggestOptions,
  Suspect,
  SyncProgress,
  Elsewhere,
  PictureAt,
  PictureView,
  Cloned,
  AffectedFile,
  ApiErrorData,
  AssetQuery,
  AssetsPage,
  AssetsSummary,
  BranchView,
  CommitFiles,
  FileDiff,
  HeadView,
  HistoryPage,
  DiscardResult,
  PullResult,
  LeftOut,
  LockRules,
  RecentEntry,
  PushSize,
  RemoteBranchView,
  RepoSummary,
  SettingKey,
  StatusView,
  ToolVersions,
  TypedMessage,
  CommitHelp,
  CommitWarning,
  RemovedRecent,
  Repair,
  DiffLine,
  LinesTo,
  MergeVersions,
  Kept,
  KeptCommit,
  MergedBranch,
  Tag,
  RevertView,
  FoundCommit,
  SearchPage,
  Protected,
  Unprotected,
  IgnoredFiles,
  RemovedRule,
  RuleCheck,
  Startable,
  CopiedRules,
  FreshCopy,
  RuleLines,
} from "./types";

/** Every rejected call throws this. `message` is safe to show. */
export class ApiError extends Error implements ApiErrorData {
  readonly kind: string;
  readonly files: AffectedFile[];

  constructor(kind: string, message: string, files: AffectedFile[] = []) {
    super(message);
    this.name = "ApiError";
    this.kind = kind;
    this.files = files;
  }
}

/**
 * Normalises any rejection: `{kind, message}` objects keep their fields;
 * anything else (Tauri argument errors arrive as plain strings) becomes
 * `internal` with its text.
 */
export function toApiError(e: unknown): ApiError {
  if (e instanceof ApiError) return e;
  if (
    typeof e === "object" &&
    e !== null &&
    typeof (e as { kind?: unknown }).kind === "string" &&
    typeof (e as { message?: unknown }).message === "string"
  ) {
    const { kind, message, files } = e as ApiErrorData;
    return new ApiError(kind, message, files);
  }
  if (e instanceof Error) return new ApiError("internal", e.message);
  return new ApiError("internal", String(e));
}

/** True when running outside Tauri (browser preview, vitest). */
export function isMock(): boolean {
  return typeof window === "undefined" || !("__TAURI_INTERNALS__" in window);
}

/** The fixture backend is only bundled for dev and tests, never in production. */
const MOCK_ALLOWED = import.meta.env.DEV || import.meta.env.MODE === "test";

/**
 * True for a production build running outside Tauri (a plain browser): no
 * backend exists, so the app shows a persistent panel instead of screens.
 */
export function runtimeMissing(
  env: { DEV: boolean; MODE: string } = import.meta.env,
): boolean {
  return isMock() && !(env.DEV || env.MODE === "test");
}

async function loadMock(): Promise<typeof import("./mock")> {
  // Written as `if (constant)` so the production build drops the import.
  if (import.meta.env.DEV || import.meta.env.MODE === "test") return import("./mock");
  throw new ApiError("internal", "Tauri runtime not available");
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    if (isMock()) return (await (await loadMock()).mockInvoke(command, args ?? {})) as T;
    return await invoke<T>(command, args);
  } catch (e) {
    throw toApiError(e);
  }
}

/** Which open the calls are meant for; 0 when nothing is open. */
let open = 0;

/**
 * From now on, calls are meant for this repository. Set it in the same breath
 * as the data on screen: the backend refuses a call for a repository that is
 * not the open one (`repository_changed`), so none can hit another one.
 */
export function useRepo(summary: RepoSummary | null): void {
  open = summary?.generation ?? 0;
}

/** A command for the repository on screen. Never send one again after a refusal. */
const callRepo = <T>(command: string, args: Record<string, unknown> = {}): Promise<T> =>
  call<T>(command, { repo: open, ...args });

/** The backend did nothing: another repository is open, and its answer is on the way. */
export const isRefused = (e: unknown): boolean => toApiError(e).kind === "repository_changed";

/** Nothing to tell about a read that ended so: its repository was opened again, or another one was. */
export const isOver = (e: unknown): boolean => isRefused(e) || toApiError(e).kind === "cancelled";

// ---- repositories ----------------------------------------------------------

export const openRepo = (path: string) => call<RepoSummary>("open_repo", { path });
export const head = () => callRepo<HeadView>("head");
/** What the person has to know about the start of the app, if anything. */
export const startWarning = () => call<ApiErrorData | null>("start_warning");
export const recentRepos = () => call<RecentEntry[]>("recent_repos");
/** Forgets a recent entry (never touches the folder). */
export const removeRecent = (path: string) => call<RemovedRecent[]>("remove_recent", { path });
export const putBackRecent = (removed: RemovedRecent[]) => call<null>("put_back_recent", { removed });

// ---- changes ---------------------------------------------------------------

export const getStatus = () => callRepo<StatusView>("get_status");
export const stagePaths = (paths: string[]) => callRepo<Replaced[]>("stage_paths", { paths });
/** Stages the replaced versions again; resolves with the files that have another one by now. */
export const undoStage = (files: Replaced[]) => callRepo<string[]>("undo_stage", { files });
/** Stages `paths` except files with conflicts and nested repositories; resolves with those. */
export const stageAll = (paths: string[]) => callRepo<LeftOut>("stage_all", { paths });
/** Answers with the staged versions that the folder does not hold, for `undoStage`. */
export const unstagePaths = (paths: string[]) => callRepo<Replaced[]>("unstage_paths", { paths });
export const discardPaths = (paths: string[]) => callRepo<DiscardResult>("discard_paths", { paths });
/** Lines as the diff showed them. Refused when one of them is not there any more. */
export const changeLines = (path: string, to: LinesTo, lines: DiffLine[]) =>
  callRepo<DiscardResult>("change_lines", { path, to, lines });
/** Returns the files that changed since, which are left as they are. */
export const undoDiscard = (id: string) => callRepo<string[]>("undo_discard", { id });
export const revertPreview = (id: string) => callRepo<RevertView>("revert_preview", { id });
/** A new commit that undoes `id`. Refused when `head` is not the last commit any more. */
export const revert = (id: string, head: string) => callRepo<string>("revert", { id, head });
export const canUndoCommit = (id: string) => callRepo<boolean>("can_undo_commit", { id });
/** Takes the last commit back while no server has it. Resolves with its message. */
export const commitHelp = () => callRepo<CommitHelp>("commit_help");
/** For this repository only. */
export const setIdentity = (name: string, email: string) => callRepo<null>("set_identity", { name, email });
export const undoCommit = (id: string) => callRepo<string>("undo_commit", { id });
export const kept = () => callRepo<Kept[]>("kept");
export const keptCommits = () => callRepo<KeptCommit[]>("kept_commits");
/** Brings it back as a branch, and resolves with the name of that. */
export const getCommitBack = (id: string) => callRepo<string>("get_commit_back", { id });
/** `undoDiscard` also in place of newer versions, which are kept in turn. */
export const undoDiscardOver = (id: string) => callRepo<DiscardResult>("undo_discard_over", { id });
/** The two versions of a file with a conflict. */
export const mergeVersions = (path: string) => callRepo<MergeVersions>("merge_versions", { path });
/** Solves a conflict with one version, whole. Again with the other one: until the merge is finished. */
export const takeVersion = (path: string, side: "mine" | "theirs") => callRepo<DiscardResult>("take_version", { path, side });
/** Puts `path` in the folder as commit `id` had it, there under the name `then`. */
export const putOldVersion = (path: string, id: string, then: string) =>
  callRepo<DiscardResult>("put_old_version", { path, id, then });
/** Opens a conflict again that was marked as resolved. */
export const unresolve = (path: string) => callRepo<void>("unresolve", { path });
/** Files of LFS that never arrived. */
export const missingAssets = () => callRepo<string[]>("missing_assets");
/** Downloads them; returns those that the server lacks too. */
export const downloadMissing = () => callRepo<string[]>("download_missing");
export const abortMerge = () => callRepo<DiscardResult>("abort_merge");
/** Resolves with the new 40-char commit id. */
/** Rejects with `left_over_staged` when it would contain left-over files, unless `withLeftOver`. */
export const commit = (message: string, withLeftOver = false) => callRepo<string>("commit", { message, withLeftOver });
/** Restores left-over files; resolves with those it kept (edited since, staged, new or unknown). */
export const restoreLeftOver = (paths: string[]) => callRepo<string[]>("restore_left_over", { paths });
export const fileDiff = (path: string, staged: boolean, full = false, ignoreSpaces = false) =>
  callRepo<FileDiff>("file_diff", { path, staged, full, ignoreSpaces });

// ---- branches and sync -----------------------------------------------------

export const listBranches = () => callRepo<BranchView[]>("list_branches");
export const listRemoteBranches = () => callRepo<RemoteBranchView[]>("list_remote_branches");
export const createBranch = (name: string, start?: string) =>
  callRepo<null>("create_branch", start === undefined ? { name } : { name, start });
/** The branch on the server keeps its old name. */
export const renameBranch = (old: string, name: string) => callRepo<null>("rename_branch", { old, new: name });
/** Those checked out last, the latest first; some may be gone. */
export const recentBranches = () => callRepo<string[]>("recent_branches");
export const mergedBranches = () => callRepo<MergedBranch[]>("merged_branches");
/** Deletes none of them when one is not merged any more. */
export const deleteMerged = (names: string[]) => callRepo<null>("delete_merged", { names });
export const listTags = () => callRepo<Tag[]>("list_tags");
/** On this computer only. An empty message makes a tag without one. */
export const createTag = (name: string, commit: string, message: string) =>
  callRepo<null>("create_tag", { name, commit, message });
/** Refused while the server lacks its commit. */
export const pushTag = (name: string) => callRepo<null>("push_tag", { name });
/** Refused for one that the server has. */
export const deleteTag = (name: string) => callRepo<null>("delete_tag", { name });
export const switchBranch = (name: string) => callRepo<null>("switch_branch", { name });
export const deleteBranch = (name: string) => callRepo<null>("delete_branch", { name });
/** `fetch` command (named so it does not shadow the global `fetch`). */
export const checkServer = () => callRepo<null>("check_server");
export const fetchRemote = () => callRepo<null>("fetch");
export const pull = () => callRepo<null>("pull");
/** What a combine will do; changes nothing. */
export const combinePreview = () => callRepo<CombineView>("combine_preview");
/** The same for another branch. Asks nothing of the server. */
export const updatePreview = (from: string) => callRepo<CombineView>("update_preview", { from });
/** Brings the new commits of the branch `from` into the present one. */
export const updateFrom = (from: string, ours: string, theirs: string, choices: Record<string, "mine" | "theirs">) =>
  callRepo<null>("update_from", { from, ours, theirs, choices });
/** Joins the two commits of a preview. Pushes nothing. */
export const combine = (ours: string, theirs: string, choices: Record<string, "mine" | "theirs"> = {}) =>
  callRepo<null>("combine", { ours, theirs, choices });
/** `pull` past open changes in `paths`: which version stays. Mine is kept either way. */
export const pullChoosing = (paths: string[], side: "mine" | "theirs") =>
  callRepo<PullResult>("pull_choosing", { paths, side });
/** The two versions of a file that was changed on both sides. */
export const combineVersions = (ours: string, theirs: string, path: string) =>
  callRepo<MergeVersions>("combine_versions", { ours, theirs, path });
/** How much a push would send, as of the last fetch. Asks no server. */
export const pushSize = (branch: string) => callRepo<PushSize>("push_size", { branch });
export const push = (branch: string, setUpstream = false) =>
  callRepo<null>("push", { branch, setUpstream });
/** `null`: nothing runs, or git has not said yet. */
export const networkProgress = () => callRepo<SyncProgress | null>("network_progress");
export const cancelNetwork = () => callRepo<null>("cancel_network");
/** `git remote set-head origin --auto`; resolves with the default branch (`origin/main`). */
export const detectDefaultBranch = () => callRepo<string>("detect_default_branch");

// ---- history ---------------------------------------------------------------

export const historyPage = (skip: number, limit: number) =>
  callRepo<HistoryPage>("history_page", { skip, limit });
/** Files commit `id` changed against its first parent. */
export const commitFiles = (id: string) => callRepo<CommitFiles>("commit_files", { id });
/** Commits with every word of `text` in message or author, after the first `skip`. */
export const searchHistory = (text: string, skip: number) => callRepo<SearchPage>("search_history", { text, skip });
/** Commits of the present branch that changed a file, also under its earlier names. */
export const fileHistory = (path: string, skip: number, limit: number) =>
  callRepo<FoundCommit[]>("file_history", { path, skip, limit });
/** The message of commit `id` after its first line; empty when there is none. */
export const commitDescription = (id: string) => callRepo<string>("commit_description", { id });
export const commitFileDiff = (id: string, path: string, full = false, ignoreSpaces = false) =>
  callRepo<FileDiff>("commit_file_diff", { id, path, full, ignoreSpaces });

// ---- assets ----------------------------------------------------------------

/** Brings the list of protected files up to date: slow the first time (a large repository), then quick. */
export const loadAssets = () => callRepo<AssetsSummary>("load_assets");
/** Rows `offset..offset + limit` (at most 500) of the filtered list; `facets` adds the filter counts. */
export const assetsPage = (query: AssetQuery, offset: number, limit: number, facets: boolean) =>
  callRepo<AssetsPage>("assets_page", { query, offset, limit, facets });

// ---- lock rules and settings -----------------------------------------------

/** Lockable patterns of the default branch's root `.gitattributes`. */
export const lockRules = () => callRepo<LockRules>("lock_rules");
export const toolVersions = () => call<ToolVersions>("tool_versions");
/** Whether git has the filter that hands files to Git LFS. */
export const lfsReady = () => callRepo<boolean>("lfs_ready");
/** `git lfs install --local`: for this repository only. */
/** Paths over 260 characters, in this repository only. */
export const allowLongPaths = () => callRepo<null>("allow_long_paths");
export const setUpLfs = () => callRepo<null>("set_up_lfs");
/** Writes fsmonitor / untracked-cache / index v4 / manyFiles to the local config. */
export const applyLargeRepoSettings = () => callRepo<null>("apply_large_repo_settings");
export const largeRepoSettings = () => callRepo<boolean>("large_repo_settings");
export const removeLargeRepoSettings = () => callRepo<null>("remove_large_repo_settings");
export const getSetting = (key: SettingKey) => call<string | null>("get_setting", { key });
export const setSetting = (key: SettingKey, value: string) => call<null>("set_setting", { key, value });

/** The commit message kept for the repository at `root`; empty when there is none. */
export const typedMessage = (root: string) => call<TypedMessage>("typed_message", { root });
/** For the merge that is open in `repo`, refused when that is not the open one any more; an empty one is forgotten. */
export const keepMergeMessage = (repo: number, message: string) => call<null>("keep_merge_message", { repo, message });
export const keepMessage = (root: string, message: TypedMessage) => call<null>("keep_message", { root, message });

// ---- repository files ------------------------------------------------------

export const repoFiles = () => callRepo<RepoFilesView>("repo_files");
/** The text for a new file. Writes nothing. */
export const suggestRepoFile = (id: RepoFileId, options: SuggestOptions) =>
  callRepo<string>("suggest_repo_file", { id, options });
/** Writes a new file; refuses when there is one. Stages nothing. */
export const createRepoFile = (id: RepoFileId, text: string) => callRepo<null>("create_repo_file", { id, text });
/** Removes the file that was just created, only while it still says `text`. */
export const repairRepoFile = (id: RepoFileId) => callRepo<Repair>("repair_repo_file", { id });
export const undoRepairRepoFile = (id: RepoFileId, done: Repair) =>
  callRepo<null>("undo_repair_repo_file", { id, done });
/** New files that the usual rules would hide in an Unreal project without a `.gitignore`. */
export const missingIgnore = () => callRepo<number | null>("missing_ignore");
export const undoRepoFile = (id: RepoFileId, text: string) => callRepo<null>("undo_repo_file", { id, text });
/**
 * Whether the last action can still be taken back: the file says what was
 * written (with `added`: ends with it), and it is not committed.
 */
export const canUndoRepoFile = (id: RepoFileId, text: string, added: boolean) =>
  callRepo<boolean>("can_undo_repo_file", { id, text, added });
/** Null where no repository can start: only an Unreal project without Git is offered one. */
export const startable = (path: string) => call<Startable | null>("startable", { path });
/** An error means that the folder is not there. */
export const cloneRepo = (address: string, path: string) => call<Cloned>("clone_repo", { address, path });
export const changedElsewhere = () => callRepo<Elsewhere[]>("changed_elsewhere");
export const readPicture = ({ path, at }: PictureAt) => callRepo<PictureView>("read_picture", { path, at });
export const fetchPicture = ({ path, at }: PictureAt) => callRepo<null>("fetch_picture", { path, at });
export const cloneProgress = () => call<SyncProgress | null>("clone_progress");
export const cancelClone = () => call<null>("cancel_clone");
export const startRepo = (path: string, leaveOut: boolean, protect: boolean) =>
  call<string[]>("start_repo", { path, leaveOut, protect });
export const licenceText = (id: LicenceId, year: number, holder: string) =>
  call<string>("licence_text", { id, year, holder });
/** Opens a text file or a picture in the person's own program for it. */
export const openFile = (path: string) => callRepo<null>("open_file", { path });
/** A path that is gone shows the nearest folder; null is the repository. */
export const showInExplorer = (path: string | null) => callRepo<null>("show_in_explorer", { path });
export const openTerminal = () => callRepo<null>("open_terminal");
/** Folders without a file in them: Git does not keep those. */
export const emptyFolders = () => callRepo<string[]>("empty_folders");
/** Puts a `.gitkeep` into them; returns those that got one. */
export const keepFolders = (folders: string[]) => callRepo<string[]>("keep_folders", { folders });
export const undoKeepFolders = (folders: string[]) => callRepo<null>("undo_keep_folders", { folders });
/** Adds lines to the end of the `.gitignore`; returns what was added. */
export const addRules = (rules: string[]) => callRepo<string>("add_rules", { rules });
/** Ignores new files, in the `.gitignore` or only on this computer. */
export const ignore = (paths: string[], target: IgnoreTarget, onlyHere: boolean) =>
  callRepo<Ignored>("ignore", { paths, target, onlyHere });
/** The same for folders whose files are staged already: they leave the commit. */
export const ignoreFolders = (folders: string[]) => callRepo<Ignored>("ignore_folders", { folders });
export const undoIgnore = (added: string, created: boolean, onlyHere: boolean) =>
  callRepo<null>("undo_ignore", { added, created, onlyHere });
/** Takes `addRules` back, only while the file still ends with `added`. */
export const ignoredFiles = () => callRepo<IgnoredFiles>("ignored_files");
/** At most 20 paths that begin with `typed`; folders end in `/`. */
export const pathsLike = (typed: string) => callRepo<string[]>("paths_like", { typed });
export const freshCopy = () => callRepo<FreshCopy>("fresh_copy");
export const rulesToCopy = (other: string) => callRepo<RuleLines>("rules_to_copy", { other });
export const copyRules = (ignore: string[], attributes: string[]) => callRepo<CopiedRules>("copy_rules", { ignore, attributes });
export const undoCopyRules = (copied: CopiedRules) => callRepo<null>("undo_copy_rules", { copied });
export const checkRules = () => callRepo<RuleCheck>("check_rules");
export const removeRule = (line: number, rule: string) => callRepo<RemovedRule>("remove_rule", { line, rule });
export const undoRemoveRule = (removed: RemovedRule) => callRepo<null>("undo_remove_rule", { ...removed });
export const unprotected = () => callRepo<Unprotected[]>("unprotected");
/** Writes the rules that keep files with these endings in LFS. */
export const protect = (endings: string[]) => callRepo<Protected>("protect", { endings });
export const undoProtect = (made: Protected) => callRepo<null>("undo_protect", { ...made });
export const undoAddRules = (added: string) => callRepo<null>("undo_add_rules", { added });
/** Staged files that look as if they hold a password. */
export const stagedSecrets = () => callRepo<Suspect[]>("staged_secrets");
export const stagedWarnings = () => callRepo<CommitWarning[]>("staged_warnings");
/** What the rules in `text` would match. Writes nothing. */
export const previewRules = (text: string) => callRepo<RulePreview>("preview_rules", { text });
export const whyIgnored = (path: string) => callRepo<IgnoreReason>("why_ignored", { path });
/** Stages the removal of files that a rule ignores; they stay on the disk. */
export const stopTracking = (paths: string[]) => callRepo<null>("stop_tracking", { paths });

/** The title of the window. A page title alone does not reach it. */
export function setWindowTitle(title: string): void {
  document.title = title;
  if (isMock()) return;
  // Only decoration: a failure is not worth a message.
  void getCurrentWindow().setTitle(title).catch(() => {});
}

// ---- Unreal Editor ---------------------------------------------------------

export const compareCheck = (target: CompareTarget) => callRepo<CompareCheck>("compare_check", { target });
/** Gets both versions ready. The id is good for one `compareOpen`. */
export const comparePrepare = (target: CompareTarget) => callRepo<{ id: string; engine: string }>("compare_prepare", { target });
export const compareOpen = (id: string) => callRepo<null>("compare_open", { id });
/** Stops the preparing, if any. */
export const cancelCompare = () => callRepo<null>("cancel_compare");
export const unrealEngines = () => call<Engine[]>("unreal_engines");
/** Answers with the new list. */
export const addEngineFolder = (folder: string) => call<Engine[]>("add_engine_folder", { folder });
export const removeEngineFolder = (folder: string) => call<Engine[]>("remove_engine_folder", { folder });

// ---- events and dialogs ----------------------------------------------------

/** Subscribes to `repo-changed` events of the repository on screen. Returns an unsubscribe. */
export async function onRepoChanged(handler: () => void): Promise<() => void> {
  // An event of the repository before can still be on its way.
  const heard = (generation: number) => {
    if (generation === open) handler();
  };
  if (isMock()) return (await loadMock()).mockListenRepoChanged(heard);
  return listen<number>("repo-changed", (e) => heard(e.payload));
}

/** An editor that Gate started for the repository on screen has ended. */
export async function onCompareClosed(handler: () => void): Promise<() => void> {
  const heard = (generation: number) => {
    if (generation === open) handler();
  };
  if (isMock()) return (await loadMock()).mockListenCompareClosed(heard);
  return listen<number>("compare-closed", (e) => heard(e.payload));
}

/** The person closes the window: it stays for a moment, for what is not written down yet. */
export async function onClosing(handler: () => void): Promise<() => void> {
  if (isMock()) return (await loadMock()).mockListenClosing(handler);
  return listen("window-closing", handler);
}

/** Something is dragged over the window (`path`: the first of it), let go there, or gone again (`null`). */
export async function onDrag(handler: (path: string | null, dropped: boolean) => void): Promise<() => void> {
  if (isMock()) return (await loadMock()).mockListenDrag(handler);
  type Dragged = { paths: string[] };
  const stops = await Promise.all([
    listen<Dragged>("tauri://drag-enter", (e) => handler(e.payload.paths[0] ?? null, false)),
    listen<Dragged>("tauri://drag-drop", (e) => handler(e.payload.paths[0] ?? null, true)),
    listen("tauri://drag-leave", () => handler(null, false)),
  ]);
  return () => stops.forEach((stop) => stop());
}

/** Browser preview only: the path to open on start (null in Tauri or with `?empty`). */
export async function mockAutoOpen(): Promise<string | null> {
  if (!isMock() || !MOCK_ALLOWED) return null;
  return (await loadMock()).mockAutoOpenPath();
}

/** Folder picker; `null` when the user cancels. */
export async function pickFolder(title = "Open repository"): Promise<string | null> {
  try {
    if (isMock()) return (await loadMock()).mockPickFolder();
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ directory: true, multiple: false, title });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    throw toApiError(e);
  }
}
