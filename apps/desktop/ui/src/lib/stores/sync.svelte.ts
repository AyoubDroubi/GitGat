import * as api from "../api";
import { toApiError } from "../api";
import { branches } from "./branches.svelte";
import { changes } from "./changes.svelte";
import { history } from "./history.svelte";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

export type SyncOp = "fetch" | "pull" | "push";

export const RUNNING_LABEL: Record<SyncOp, string> = {
  fetch: "Fetching…",
  pull: "Pulling…",
  push: "Pushing…",
};

/** Messages for the error kinds the user can act on. */
const KIND_MESSAGE: Record<string, string> = {
  busy: "Another sync is running",
  rejected_non_fast_forward: "Remote has new commits — pull first",
};

/** Refreshes everything a sync or a branch change can move. */
export async function refreshAfterGitChange(): Promise<void> {
  await Promise.all([changes.refresh(), repo.refreshHead(), branches.refresh(), history.refresh()]);
}

/**
 * On every debounced `repo-changed` (besides the status refresh): the head
 * branch, the branch list once it has been shown, and the history when its
 * tips moved, so a commit or switch made in a terminal shows up everywhere.
 * Returns an unsubscribe.
 */
export function watchExternalChanges(): () => void {
  return changes.onExternalChange(() => {
    void repo.refreshHead();
    if (branches.loaded) void branches.refresh();
    void history.revalidate();
  });
}

/** The one network operation (fetch/pull/push) that may run at a time. */
class SyncStore {
  running = $state<SyncOp | null>(null);
  /** The running operation was asked to stop. */
  cancelling = $state(false);
  /** Unix ms of the last successful fetch or pull this session. */
  lastFetched = $state<number | null>(null);

  /**
   * Runs `op`. A second start while one runs does nothing (the buttons are
   * disabled; this guards double clicks). `push` defaults to the head branch
   * and publishes it (`setUpstream`) when it has no upstream yet.
   */
  async run(op: SyncOp, branch?: string, setUpstream?: boolean): Promise<boolean> {
    if (this.running || !repo.summary) return false;
    const target = branch ?? repo.head?.name;
    if (op === "push" && !target) return false;
    const upstream = setUpstream ?? (op === "push" && branch === undefined && (!repo.head?.upstream || repo.head.gone));
    this.running = op;
    this.cancelling = false;
    let ok = false;
    try {
      if (op === "fetch") await api.fetchRemote();
      else if (op === "pull") await api.pull();
      else await api.push(target!, upstream);
      ok = true;
      if (op !== "push") this.lastFetched = Date.now();
      toasts.success(
        op === "fetch" ? "Fetched from origin" : op === "pull" ? "Pulled from origin" : `Pushed ${target}`,
      );
    } catch (e) {
      const err = toApiError(e);
      if (err.kind === "cancelled") toasts.info(`${op[0].toUpperCase()}${op.slice(1)} cancelled`);
      else if (err.kind === "interrupted") toasts.info(err.message);
      else if (KIND_MESSAGE[err.kind]) toasts.error({ message: KIND_MESSAGE[err.kind] });
      else toasts.error(err);
    } finally {
      this.running = null;
      this.cancelling = false;
      // A failed or cancelled fetch changed nothing locally.
      if (ok || op !== "fetch") await refreshAfterGitChange();
    }
    return ok;
  }

  /** Stops the running network operation (harmless when none runs). */
  async cancel(): Promise<void> {
    if (!this.running) return;
    this.cancelling = true;
    try {
      await api.cancelNetwork();
    } catch (e) {
      toasts.error(e);
    }
  }
}

export const sync = new SyncStore();
