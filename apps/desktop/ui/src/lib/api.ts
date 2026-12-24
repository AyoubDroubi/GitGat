// The only module that talks to the backend. Inside Tauri every function is
// an `invoke` of the command of the same name; in a plain browser (preview,
// tests) the fixture backend in mock.ts answers instead.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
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
  LeftOut,
  LockRules,
  RecentEntry,
  RemoteBranchView,
  RepoSummary,
  SettingKey,
  StatusView,
  ToolVersions,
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

// ---- repositories ----------------------------------------------------------

export const openRepo = (path: string) => call<RepoSummary>("open_repo", { path });
export const head = () => call<HeadView>("head");
export const recentRepos = () => call<RecentEntry[]>("recent_repos");
/** Forgets a recent entry (never touches the folder). */
export const removeRecent = (path: string) => call<null>("remove_recent", { path });

// ---- changes ---------------------------------------------------------------

export const getStatus = () => call<StatusView>("get_status");
export const stagePaths = (paths: string[]) => call<null>("stage_paths", { paths });
/** Stages `paths` except files with conflicts and nested repositories; resolves with those. */
export const stageAll = (paths: string[]) => call<LeftOut>("stage_all", { paths });
export const unstagePaths = (paths: string[]) => call<null>("unstage_paths", { paths });
export const discardPaths = (paths: string[]) => call<null>("discard_paths", { paths });
/** Resolves with the new 40-char commit id. */
/** Rejects with `left_over_staged` when it would contain left-over files, unless `withLeftOver`. */
export const commit = (message: string, withLeftOver = false) => call<string>("commit", { message, withLeftOver });
/** Restores left-over files; resolves with those it kept (edited since, staged, new or unknown). */
export const restoreLeftOver = (paths: string[]) => call<string[]>("restore_left_over", { paths });
export const fileDiff = (path: string, staged: boolean, full = false) =>
  call<FileDiff>("file_diff", { path, staged, full });

// ---- branches and sync -----------------------------------------------------

export const listBranches = () => call<BranchView[]>("list_branches");
export const listRemoteBranches = () => call<RemoteBranchView[]>("list_remote_branches");
export const createBranch = (name: string, start?: string) =>
  call<null>("create_branch", start === undefined ? { name } : { name, start });
export const switchBranch = (name: string) => call<null>("switch_branch", { name });
export const deleteBranch = (name: string) => call<null>("delete_branch", { name });
/** `fetch` command (named so it does not shadow the global `fetch`). */
export const fetchRemote = () => call<null>("fetch");
export const pull = () => call<null>("pull");
export const push = (branch: string, setUpstream = false) =>
  call<null>("push", { branch, setUpstream });
export const cancelNetwork = () => call<null>("cancel_network");
/** `git remote set-head origin --auto`; resolves with the default branch (`origin/main`). */
export const detectDefaultBranch = () => call<string>("detect_default_branch");

// ---- history ---------------------------------------------------------------

export const historyPage = (skip: number, limit: number) =>
  call<HistoryPage>("history_page", { skip, limit });
/** Files commit `id` changed against its first parent. */
export const commitFiles = (id: string) => call<CommitFiles>("commit_files", { id });
export const commitFileDiff = (id: string, path: string, full = false) =>
  call<FileDiff>("commit_file_diff", { id, path, full });

// ---- assets ----------------------------------------------------------------

/** Brings the list of protected files up to date: slow the first time (a large repository), then quick. */
export const loadAssets = () => call<AssetsSummary>("load_assets");
/** Rows `offset..offset + limit` (at most 500) of the filtered list; `facets` adds the filter counts. */
export const assetsPage = (query: AssetQuery, offset: number, limit: number, facets: boolean) =>
  call<AssetsPage>("assets_page", { query, offset, limit, facets });

// ---- lock rules and settings -----------------------------------------------

/** Lockable patterns of the default branch's root `.gitattributes`. */
export const lockRules = () => call<LockRules>("lock_rules");
export const toolVersions = () => call<ToolVersions>("tool_versions");
/** Writes fsmonitor / untracked-cache / index v4 / manyFiles to the local config. */
export const applyLargeRepoSettings = () => call<null>("apply_large_repo_settings");
export const getSetting = (key: SettingKey) => call<string | null>("get_setting", { key });
export const setSetting = (key: SettingKey, value: string) => call<null>("set_setting", { key, value });

// ---- events and dialogs ----------------------------------------------------

/** Subscribes to the backend's `repo-changed` event. Returns an unsubscribe. */
export async function onRepoChanged(handler: () => void): Promise<() => void> {
  if (isMock()) return (await loadMock()).mockListenRepoChanged(handler);
  return listen("repo-changed", () => handler());
}

/** Browser preview only: the path to open on start (null in Tauri or with `?empty`). */
export async function mockAutoOpen(): Promise<string | null> {
  if (!isMock() || !MOCK_ALLOWED) return null;
  return (await loadMock()).mockAutoOpenPath();
}

/** Folder picker; `null` when the user cancels. */
export async function pickFolder(): Promise<string | null> {
  try {
    if (isMock()) return (await loadMock()).mockPickFolder();
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ directory: true, multiple: false, title: "Open repository" });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    throw toApiError(e);
  }
}
