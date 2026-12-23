// The only module that talks to the backend. Inside Tauri every function is
// an `invoke` of the command of the same name; in a plain browser (preview,
// tests) the fixture backend in mock.ts answers instead.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { mockInvoke, mockPickFolder } from "./mock";
import type {
  ApiErrorData,
  BranchView,
  FileDiff,
  HistoryPage,
  RecentEntry,
  RepoSummary,
  StatusView,
} from "./types";

/** Every rejected call throws this. `message` is safe to show. */
export class ApiError extends Error implements ApiErrorData {
  readonly kind: string;

  constructor(kind: string, message: string) {
    super(message);
    this.name = "ApiError";
    this.kind = kind;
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
    const { kind, message } = e as ApiErrorData;
    return new ApiError(kind, message);
  }
  if (e instanceof Error) return new ApiError("internal", e.message);
  return new ApiError("internal", String(e));
}

/** True when running outside Tauri (browser preview, vitest). */
export function isMock(): boolean {
  return typeof window === "undefined" || !("__TAURI_INTERNALS__" in window);
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    if (isMock()) return (await mockInvoke(command, args ?? {})) as T;
    return await invoke<T>(command, args);
  } catch (e) {
    throw toApiError(e);
  }
}

// ---- repositories ----------------------------------------------------------

export const openRepo = (path: string) => call<RepoSummary>("open_repo", { path });
export const recentRepos = () => call<RecentEntry[]>("recent_repos");

// ---- changes ---------------------------------------------------------------

export const getStatus = () => call<StatusView>("get_status");
export const stagePaths = (paths: string[]) => call<null>("stage_paths", { paths });
export const unstagePaths = (paths: string[]) => call<null>("unstage_paths", { paths });
export const discardPaths = (paths: string[]) => call<null>("discard_paths", { paths });
/** Resolves with the new 40-char commit id. */
export const commit = (message: string) => call<string>("commit", { message });
export const fileDiff = (path: string, staged: boolean, full = false) =>
  call<FileDiff>("file_diff", { path, staged, full });

// ---- branches and sync -----------------------------------------------------

export const listBranches = () => call<BranchView[]>("list_branches");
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

// ---- history ---------------------------------------------------------------

export const historyPage = (skip: number, limit: number) =>
  call<HistoryPage>("history_page", { skip, limit });

// ---- events and dialogs ----------------------------------------------------

/** Subscribes to the backend's `repo-changed` event. Returns an unsubscribe. */
export async function onRepoChanged(handler: () => void): Promise<() => void> {
  if (isMock()) return () => {};
  return listen("repo-changed", () => handler());
}

/** Folder picker; `null` when the user cancels. */
export async function pickFolder(): Promise<string | null> {
  if (isMock()) return mockPickFolder();
  try {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ directory: true, multiple: false, title: "Open repository" });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    throw toApiError(e);
  }
}
