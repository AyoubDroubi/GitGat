import * as api from "../api";
import { toApiError } from "../api";
import { branches } from "./branches.svelte";
import { changes } from "./changes.svelte";
import { elsewhere } from "./elsewhere.svelte";
import { history } from "./history.svelte";
import { repo } from "./repo.svelte";
import { splitPath } from "../format";
import type { CombineView, SyncProgress } from "../types";
import { view } from "../view.svelte";
import { toasts } from "./toast.svelte";

export type SyncOp = "fetch" | "pull" | "push";

export const PROGRESS_EVERY_MS = 500;

/** While the window is in front. */
export const CHECK_EVERY_MS = 10 * 60_000;
/** When the person comes back to the window. */
export const CHECK_ON_RETURN_MS = 5 * 60_000;
/** After so many failures only a click asks the server again. */
const FAILURES = 2;

export const RUNNING_LABEL: Record<SyncOp, string> = {
  fetch: "Fetching…",
  pull: "Pulling…",
  push: "Pushing…",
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
    void elsewhere.load();
  });
}

/**
 * The one network operation (fetch/pull/push) that may run at a time in the
 * open repository. One that still runs in the repository before is not shown
 * here: it goes on by itself, and only its result is told, with its name.
 */
class SyncStore {
  running = $state<SyncOp | null>(null);
  /** The running operation was asked to stop. */
  cancelling = $state(false);
  /** How far the running operation is, once git says so. */
  progress = $state.raw<SyncProgress | null>(null);
  /** Unix ms of the last successful fetch or pull this session. */
  lastFetched = $state<number | null>(null);
  /** "Detect default branch" is running (holds the backend's network slot). */
  detecting = $state(false);

  /** Both sides have new commits: what a combine will do, for the dialog. */
  plan = $state<CombineView | null>(null);
  /** The branch that `plan` brings in; null when it is about the server's side of this one. */
  from = $state<string | null>(null);
  combining = $state(false);
  /** Assets that did not arrive are being downloaded. */
  downloading = $state(false);
  /** Which version stays, by path, for the files of `plan.both`. */
  choices = $state<Record<string, "mine" | "theirs">>({});

  /** Since when the server did not answer a check (Unix ms); null while it does. */
  offlineSince = $state<number | null>(null);
  private checking: Promise<void> | null = null;
  private failures = 0;
  private lastChecked = 0;

  /** What a sync button has to wait for, in words; null when nothing runs. */
  get waiting(): string | null {
    if (this.running) return `Wait until the ${this.running} is done`;
    if (this.combining) return "Wait until the combine is done";
    if (this.downloading) return "Wait until the assets are downloaded";
    if (this.detecting) return "Wait until the default branch is detected";
    // A branch switch rewrites the working tree: no sync may start meanwhile.
    if (branches.switching) return "Wait until the branch switch is done";
    return null;
  }

  constructor() {
    repo.onOpen(() => {
      this.running = null;
      this.progress = null;
      this.cancelling = false;
      this.detecting = false;
      this.lastFetched = null;
      this.plan = null;
      this.combining = false;
      this.downloading = false;
      this.offlineSince = null;
      this.failures = 0;
      this.lastChecked = 0;
      this.checking = null;
    });
  }

  /**
   * Asks the server for new commits, without a word: no message, no sign-in,
   * and never while something else runs. `after`: only when the last time is
   * so many ms ago.
   */
  check(after = 0): Promise<void> {
    if (!view.checks || this.checking || this.waiting || this.failures >= FAILURES) return Promise.resolve();
    if (!repo.summary?.remote || Date.now() - Math.max(this.lastChecked, this.lastFetched ?? 0) < after) return Promise.resolve();
    const here = repo.here();
    this.lastChecked = Date.now();
    const ask = async () => {
      try {
        await api.checkServer();
        if (!here.isOpen()) return;
        this.answered();
        this.lastFetched = Date.now();
        await Promise.all([repo.refreshHead(), branches.loaded ? branches.refresh() : null, history.revalidate()]);
      } catch (e) {
        // Ended for something that the person clicked, or git is at work somewhere else.
        if (!here.isOpen() || ["cancelled", "interrupted", "busy", "busy_elsewhere"].includes(toApiError(e).kind)) return;
        this.failures++;
        this.offlineSince ??= Date.now();
      }
    };
    const checking = ask().finally(() => {
      if (this.checking === checking) this.checking = null;
    });
    this.checking = checking;
    return checking;
  }

  private answered(): void {
    this.failures = 0;
    this.offlineSince = null;
  }

  /** Checks at intervals until the returned function is called. */
  startChecking(): () => void {
    const inFront = () => document.visibilityState === "visible" && document.hasFocus();
    const timer = setInterval(() => inFront() && void this.check(CHECK_EVERY_MS), 60_000);
    const back = () => void this.check(CHECK_ON_RETURN_MS);
    window.addEventListener("focus", back);
    return () => {
      clearInterval(timer);
      window.removeEventListener("focus", back);
    };
  }

  /** Ends a check: what the person clicked goes first. Call it only when `isChecking`. */
  async makeWay(): Promise<void> {
    const { checking } = this;
    if (!checking) return;
    await api.cancelNetwork().catch(() => {});
    await checking;
  }
  get isChecking(): boolean {
    return this.checking !== null;
  }

  /** Asks how far the operation is that starts now, until the returned function is called. */
  private follow(): () => void {
    const here = repo.here();
    let ended = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    this.progress = null;
    const ask = async () => {
      const progress = await api.networkProgress().catch(() => null);
      if (ended || !here.isOpen()) return;
      this.progress = progress;
      timer = setTimeout(ask, PROGRESS_EVERY_MS);
    };
    timer = setTimeout(ask, PROGRESS_EVERY_MS);
    return () => {
      ended = true;
      clearTimeout(timer);
      if (here.isOpen()) this.progress = null;
    };
  }

  /**
   * Runs `op`. A second start while one runs does nothing (the buttons are
   * disabled; this guards double clicks). `push` defaults to the head branch
   * and publishes it (`setUpstream`) when it has no upstream yet.
   */
  async run(op: SyncOp, branch?: string, setUpstream?: boolean): Promise<boolean> {
    if (this.running || this.combining || this.downloading || this.detecting || !repo.summary) return false;
    const target = branch ?? repo.head?.name;
    if (op === "push" && !target) return false;
    const upstream = setUpstream ?? (op === "push" && branch === undefined && (!repo.head?.upstream || repo.head.gone));
    const here = repo.here();
    this.running = op;
    this.cancelling = false;
    const stop = this.follow();
    let ok = false;
    try {
      if (this.checking) await this.makeWay();
      if (op === "fetch") await api.fetchRemote();
      else if (op === "pull") await api.pull();
      else await api.push(target!, upstream);
      ok = true;
      if (here.isOpen()) this.answered();
      if (op !== "push" && here.isOpen()) this.lastFetched = Date.now();
      toasts.success(
        here.say(op === "fetch" ? "Fetched from origin" : op === "pull" ? "Pulled from origin" : `Pushed ${target}`),
      );
    } catch (e) {
      const err = toApiError(e);
      const stopped = err.kind === "cancelled" || err.kind === "interrupted";
      // The server may have taken a push before git was ended here.
      if (stopped && op === "push") toasts.info(here.say("Push stopped. The server may have it already: fetch to see."));
      else if (err.kind === "cancelled") toasts.info(here.say(`${op[0].toUpperCase()}${op.slice(1)} cancelled`));
      else if (err.kind === "interrupted") toasts.info(here.say(err.message));
      else if (!here.isOpen() || !(await this.explain(op, err.kind))) here.failed(err);
    } finally {
      stop();
      if (here.isOpen()) {
        this.running = null;
        this.cancelling = false;
      }
      // Also after a failure: a pull can have changed files by then, and a fetch some of the branches.
      await refreshAfterGitChange();
    }
    return ok;
  }

  /**
   * "Detect default branch": `git remote set-head origin --auto` (a network
   * operation, so it shares the sync slot and the sync buttons wait for it).
   * On success the default branch is shown and lockability re-read.
   */
  async detectDefaultBranch(): Promise<boolean> {
    if (this.running || this.combining || this.detecting || !repo.summary) return false;
    const here = repo.here();
    this.detecting = true;
    try {
      if (this.checking) await this.makeWay();
      const branch = await api.detectDefaultBranch();
      if (here.isOpen()) repo.summary = { ...repo.summary, defaultBranch: branch };
      toasts.success(here.say(`Default branch is ${branch}`));
      await changes.refresh();
      return true;
    } catch (e) {
      here.failed(e);
      return false;
    } finally {
      if (here.isOpen()) this.detecting = false;
    }
  }

  /**
   * Shows in the dialog why a pull did not go through, or what a combine would
   * do. False when it can't be told: git's own words have to do then.
   */
  private async explain(op: SyncOp, kind: string): Promise<boolean> {
    const isDirty = op === "pull" && kind === "would_overwrite";
    if (kind !== "diverged" && !isDirty) return false;
    const here = repo.here();
    try {
      const plan = await api.combinePreview();
      if (isDirty && plan.inTheWay.length === 0) return false;
      if (here.isOpen()) {
        this.choices = {};
        this.from = null;
        this.plan = plan;
      }
      return true;
    } catch {
      return false;
    }
  }

  /** Shows what the new commits of `from` would bring, after asking the server for them. */
  async askUpdate(from: string): Promise<void> {
    if (this.waiting || !repo.summary) return;
    const here = repo.here();
    const isRemote = branches.remote.some((b) => b.name === from);
    if (isRemote && !(await this.run("fetch"))) return;
    if (!here.isOpen()) return;
    const into = repo.head?.name;
    try {
      const plan = await api.updatePreview(from);
      if (!here.isOpen()) return;
      this.choices = {};
      this.from = from;
      this.plan = plan;
    } catch (e) {
      const err = toApiError(e);
      if (/no commit in common/.test(err.message)) {
        toasts.error({ message: here.say(`${into} and ${from} have no commit in common, so Gate cannot combine them. Nothing was changed.`) });
      } else if (err.kind === "invalid_input") toasts.info(here.say(`${into} already has everything from ${from}`));
      else here.failed(err);
    }
  }

  /** Pulls past the open changes that the plan names. */
  async pullChoosing(side: "mine" | "theirs"): Promise<void> {
    const plan = this.plan;
    if (!plan || this.from || this.running || this.combining || this.detecting || !repo.summary) return;
    const here = repo.here();
    const paths = plan.inTheWay.map((f) => f.path);
    this.plan = null;
    this.running = "pull";
    this.cancelling = false;
    const stop = this.follow();
    try {
      if (this.checking) await this.makeWay();
      const { notBack, failed } = await api.pullChoosing(paths, side);
      if (notBack.length > 0) {
        const files = notBack.length === 1 ? splitPath(notBack[0]).name : `${notBack.length} files`;
        const pull = failed ? `The pull stopped: ${failed.message}` : "Pulled from origin.";
        const message = here.say(`${pull} Your version of ${files} is not back in the folder. Gate keeps it for 14 days.`);
        toasts.error({ kind: "not_back", message });
        return;
      }
      if (failed) throw failed;
      if (here.isOpen()) this.lastFetched = Date.now();
      toasts.success(
        here.say(
          side === "mine"
            ? "Pulled from origin. Your changes stay on top, not committed."
            : "Pulled from origin. Gate keeps your version for 14 days.",
        ),
      );
    } catch (e) {
      const err = toApiError(e);
      if (err.kind === "cancelled" || err.kind === "interrupted") toasts.info(here.say(err.message));
      else here.failed(err);
    } finally {
      stop();
      if (here.isOpen()) {
        this.running = null;
        this.cancelling = false;
      }
      await refreshAfterGitChange();
    }
  }

  /** Does what the open plan says, and nothing else. */
  async combine(): Promise<boolean> {
    const { plan, from } = this;
    if (!plan || this.running || this.combining || this.detecting || !repo.summary) return false;
    const here = repo.here();
    this.combining = true;
    this.cancelling = false;
    const stop = this.follow();
    let ok = false;
    try {
      if (this.checking) await this.makeWay();
      const choices = $state.snapshot(this.choices);
      if (from) await api.updateFrom(from, plan.ours, plan.theirs, choices);
      else await api.combine(plan.ours, plan.theirs, choices);
      ok = true;
      const n = plan.theirsCount;
      const commits = n === 1 ? "1 commit" : `${n} commits`;
      toasts.success(
        here.say(
          from
            ? `${plan.branch} now has ${commits} more from ${from}. Not pushed yet.`
            : `Combined with ${commits} from the server. Not pushed yet.`,
        ),
      );
    } catch (e) {
      const err = toApiError(e);
      if (err.kind === "cancelled" || err.kind === "interrupted") toasts.info(here.say(err.message));
      else here.failed(err);
    } finally {
      stop();
      if (here.isOpen()) {
        this.combining = false;
        this.cancelling = false;
        this.plan = null;
      }
      // Also after a failure: a file held open can stop it half way.
      await refreshAfterGitChange();
    }
    return ok;
  }

  /** Downloads the assets that did not arrive. Resolves with those that the server lacks, or null. */
  async download(): Promise<string[] | null> {
    if (this.waiting || !repo.summary) return null;
    const here = repo.here();
    this.downloading = true;
    this.cancelling = false;
    const stop = this.follow();
    try {
      if (this.checking) await this.makeWay();
      const lacking = await api.downloadMissing();
      if (lacking.length === 0) toasts.success(here.say("Downloaded the missing assets"));
      return here.isOpen() ? lacking : null;
    } catch (e) {
      const err = toApiError(e);
      if (err.kind === "cancelled" || err.kind === "interrupted") toasts.info(here.say("Download stopped. What arrived stays."));
      else here.failed(err);
      return null;
    } finally {
      stop();
      if (here.isOpen()) {
        this.downloading = false;
        this.cancelling = false;
      }
      await refreshAfterGitChange();
    }
  }

  /** Stops the running network operation (harmless when none runs). */
  async cancel(): Promise<void> {
    if (!this.running && !this.combining && !this.downloading) return;
    this.cancelling = true;
    try {
      await api.cancelNetwork();
    } catch (e) {
      toasts.error(e);
    }
  }
}

export const sync = new SyncStore();
