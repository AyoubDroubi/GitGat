import * as api from "../api";
import { KIND_MESSAGE, leavesFiles } from "../messages";
import type { ApiErrorData } from "../types";

export type ToastTone = "error" | "info" | "success";

export interface ToastItem {
  id: number;
  tone: ToastTone;
  message: string;
  /** It is about files that Changes lists: offers the way there. */
  toChanges: boolean;
  /** Something to do about it, for as long as the message is there. */
  action?: { label: string; run: () => void };
}

export interface ErrorOptions {
  /**
   * The error comes from work the user didn't start (a watcher-driven
   * refresh, a list reload): repeats within 10 s are dropped. Errors of a
   * user action always show.
   */
  background?: boolean;
}

/** Errors have no time: they stay until dismissed, for whoever reads late or slowly. */
const LIFETIME_MS = { info: 4000, success: 4000 } as const;
/** Long enough to read it and get there. */
const UNDO_MS = 10_000;
/** An error that the notice in Changes now says too goes after this. */
const BESIDE_NOTICE_MS = 8000;
/** An identical background error (same kind and message) within this window shows once. */
export const ERROR_DEDUP_MS = 10_000;

/** What git says when a path is too long, up to the command that the button runs. */
const LONG_PATHS = " with `git config core.longpaths true`";

class ToastStore {
  items = $state<ToastItem[]>([]);
  private next = 1;
  /** Toast id → what is left of its time. Without a timer the time stands still. */
  private lives = new Map<number, { rest: number; since: number; timer: ReturnType<typeof setTimeout> | null }>();
  /** Toast id → what keeps it: the pointer over it, the focus in it. */
  private held = new Map<number, Set<"pointer" | "focus">>();
  /** `kind|message` → when it was last shown (ms). */
  private recentErrors = new Map<string, number>();
  /** Toast id → `kind|message` of the error it shows. */
  private errorKeys = new Map<number, string>();
  /**
   * Toasts about a switch or pull that left files. They stay while those
   * files are there, not for a fixed time: id → when it was shown, and whether
   * a status has listed left-over files since.
   */
  private leftFiles = new Map<number, { at: number; listed: boolean }>();

  /**
   * Shows an error's `message` (never its kind or a debug dump).
   * Background errors: repeats of the same kind and message within 10 s (a
   * failing watcher-driven refresh every second) are dropped. User-initiated
   * errors always show; an identical one still on screen is bumped (moved to
   * the newest place) instead of stacking.
   */
  error(e: ApiErrorData | unknown, { background = false }: ErrorOptions = {}): void {
    const message =
      typeof e === "object" && e !== null && typeof (e as ApiErrorData).message === "string"
        ? (e as ApiErrorData).message
        : String(e);
    const kind =
      typeof e === "object" && e !== null && typeof (e as ApiErrorData).kind === "string"
        ? (e as ApiErrorData).kind
        : "";
    // Not a fault: the backend refused what was meant for the repository before.
    if (kind === "repository_changed") {
      if (!background) this.info(KIND_MESSAGE.repository_changed);
      return;
    }
    const key = `${kind}|${message}`;
    const now = Date.now();
    const last = this.recentErrors.get(key);
    if (background && last !== undefined && now - last < ERROR_DEDUP_MS) return;
    for (const [k, at] of this.recentErrors) if (now - at >= ERROR_DEDUP_MS) this.recentErrors.delete(k);
    this.recentErrors.set(key, now);
    const shown = this.items.find((t) => this.errorKeys.get(t.id) === key);
    if (shown) this.dismiss(shown.id);
    const stays = kind !== "" && leavesFiles(e as ApiErrorData);
    // Without a kind it is about a repository that is no longer open.
    const isLong = kind !== "" && message.includes(LONG_PATHS);
    const id = this.push("error", isLong ? message.replace(LONG_PATHS, "") : message, stays, isLong ? this.longPaths() : undefined);
    this.errorKeys.set(id, key);
    if (stays) this.leftFiles.set(id, { at: now, listed: false });
  }

  private longPaths(): ToastItem["action"] {
    const id = this.next;
    return {
      label: "Allow long paths",
      run: () => {
        this.dismiss(id);
        void api.allowLongPaths().then(
          () => this.success("Long paths are allowed in this repository. Try again."),
          (e: unknown) => this.error(api.toApiError(e)),
        );
      },
    };
  }

  /** Every toast shown so far has a lower id. Pass it to `filesChecked`. */
  mark(): number {
    return this.next;
  }

  /**
   * A status requested at `mark` came in; `left`: it lists left-over files, or
   * can't tell. Once they are gone, so are the toasts about them. If they were
   * never listed, the toast is the only word of the failure: it stays.
   */
  filesChecked(mark: number, left: boolean): void {
    for (const [id, state] of this.leftFiles) {
      if (id >= mark) continue;
      if (left) state.listed = true;
      else if (state.listed) this.dismiss(id);
    }
  }

  /**
   * Changes shows the notice about the files. `now`: the person just came to
   * it. Otherwise it appeared beside the toast, which stays a little longer.
   */
  noticeShown(now: boolean): void {
    for (const [id, state] of this.leftFiles) {
      if (now) this.dismiss(id);
      else this.expire(id, state.at);
    }
  }

  /** Another repository is open: what was left in the one before is not its concern. */
  dismissLeftFiles(): void {
    for (const id of this.leftFiles.keys()) this.dismiss(id);
    for (const t of this.items) if (t.tone === "error" && t.action) this.dismiss(t.id);
  }

  private expire(id: number, shownAt: number): void {
    if (this.lives.has(id)) return;
    this.live(id, Math.max(0, shownAt + BESIDE_NOTICE_MS - Date.now()));
  }

  /** Gives a toast its time. It runs only while nothing holds the toast. */
  private live(id: number, rest: number): void {
    this.lives.set(id, { rest, since: 0, timer: null });
    if (!this.held.has(id)) this.run(id);
  }

  private run(id: number): void {
    const life = this.lives.get(id);
    if (!life || life.timer) return;
    life.since = Date.now();
    life.timer = setTimeout(() => this.dismiss(id), life.rest);
  }

  /** Somebody is on this toast: its time stops. */
  hold(id: number, by: "pointer" | "focus"): void {
    const holders = this.held.get(id) ?? new Set();
    this.held.set(id, holders.add(by));
    const life = this.lives.get(id);
    if (!life?.timer) return;
    clearTimeout(life.timer);
    life.timer = null;
    life.rest = Math.max(0, life.rest - (Date.now() - life.since));
  }

  /** Its time goes on once neither the pointer nor the focus is on it. */
  release(id: number, by: "pointer" | "focus"): void {
    const holders = this.held.get(id);
    holders?.delete(by);
    if (holders?.size) return;
    this.held.delete(id);
    this.run(id);
  }

  info(message: string): void {
    this.push("info", message);
  }

  success(message: string): void {
    this.push("success", message);
  }

  /** Stays until it is used, closed, or `dropUndo`: there is only one. */
  undo(message: string, run: () => void): void {
    for (const t of this.items) if (t.tone !== "error" && t.action && !this.lives.has(t.id)) this.dismiss(t.id);
    const id = this.push("success", message, false, {
      label: "Undo",
      run: () => {
        this.dismiss(id);
        run();
      },
    });
  }

  /** For something small: goes by itself, and leaves another Undo alone. */
  undoBriefly(message: string, run: () => void): void {
    const id = this.push("success", message, false, {
      label: "Undo",
      run: () => {
        this.dismiss(id);
        run();
      },
    });
    this.live(id, UNDO_MS);
  }

  dropUndo(): void {
    for (const t of this.items) if (t.tone !== "error" && t.action) this.dismiss(t.id);
  }

  dismiss(id: number): void {
    const timer = this.lives.get(id)?.timer;
    if (timer) clearTimeout(timer);
    this.lives.delete(id);
    this.held.delete(id);
    this.errorKeys.delete(id);
    this.leftFiles.delete(id);
    this.items = this.items.filter((x) => x.id !== id);
  }

  clear(): void {
    for (const { timer } of this.lives.values()) if (timer) clearTimeout(timer);
    this.lives.clear();
    this.held.clear();
    this.recentErrors.clear();
    this.errorKeys.clear();
    this.leftFiles.clear();
    this.items = [];
  }

  private push(tone: ToastTone, message: string, stays = false, action?: ToastItem["action"]): number {
    const id = this.next++;
    // Keep the newest few; an error storm must not fill the screen. An error
    // goes only when there is nothing else to let go.
    while (this.items.length > 3) {
      this.dismiss((this.items.find((t) => t.tone !== "error" && !t.action) ?? this.items.find((t) => !t.action) ?? this.items[0]).id);
    }
    this.items = [...this.items, { id, tone, message, toChanges: stays, action }];
    if (tone !== "error" && !action) this.live(id, LIFETIME_MS[tone]);
    return id;
  }
}

export const toasts = new ToastStore();
