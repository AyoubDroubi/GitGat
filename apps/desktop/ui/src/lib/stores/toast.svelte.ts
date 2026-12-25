import { KIND_MESSAGE, leavesFiles } from "../messages";
import type { ApiErrorData } from "../types";

export type ToastTone = "error" | "info" | "success";

export interface ToastItem {
  id: number;
  tone: ToastTone;
  message: string;
  /** It is about files that Changes lists: offers the way there. */
  toChanges: boolean;
}

export interface ErrorOptions {
  /**
   * The error comes from work the user didn't start (a watcher-driven
   * refresh, a list reload): repeats within 10 s are dropped. Errors of a
   * user action always show.
   */
  background?: boolean;
}

/** An error longer than this can't be read in passing: it stays until dismissed. */
export const LONG_MESSAGE = 160;

const LIFETIME_MS = { error: 8000, info: 4000, success: 4000 } as const;
/** An identical background error (same kind and message) within this window shows once. */
export const ERROR_DEDUP_MS = 10_000;

class ToastStore {
  items = $state<ToastItem[]>([]);
  private next = 1;
  private timers = new Map<number, ReturnType<typeof setTimeout>>();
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
   * the newest place with a fresh lifetime) instead of stacking.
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
    const id = this.push("error", message, stays);
    this.errorKeys.set(id, key);
    if (stays) this.leftFiles.set(id, { at: now, listed: false });
  }

  /** Every toast shown so far has a lower id. Pass it to `filesChecked`. */
  mark(): number {
    return this.next;
  }

  /**
   * A status requested at `mark` came in; `left`: it lists left-over files, or
   * can't tell. Once they are gone, so are the toasts about them. If they were
   * never listed, the toast is the only word of the failure: it gets the usual time.
   */
  filesChecked(mark: number, left: boolean): void {
    for (const [id, state] of this.leftFiles) {
      if (id >= mark) continue;
      if (left) state.listed = true;
      else if (state.listed) this.dismiss(id);
      else this.expire(id, state.at);
    }
  }

  /**
   * Changes shows the notice about the files. `now`: the person just came to
   * it. Otherwise it appeared beside the toast, which stays its usual time.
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
  }

  private expire(id: number, shownAt: number): void {
    if (this.timers.has(id)) return;
    const rest = Math.max(0, shownAt + LIFETIME_MS.error - Date.now());
    this.timers.set(
      id,
      setTimeout(() => this.dismiss(id), rest),
    );
  }

  info(message: string): void {
    this.push("info", message);
  }

  success(message: string): void {
    this.push("success", message);
  }

  dismiss(id: number): void {
    const t = this.timers.get(id);
    if (t) clearTimeout(t);
    this.timers.delete(id);
    this.errorKeys.delete(id);
    this.leftFiles.delete(id);
    this.items = this.items.filter((x) => x.id !== id);
  }

  clear(): void {
    for (const t of this.timers.values()) clearTimeout(t);
    this.timers.clear();
    this.recentErrors.clear();
    this.errorKeys.clear();
    this.leftFiles.clear();
    this.items = [];
  }

  private push(tone: ToastTone, message: string, stays = false): number {
    const id = this.next++;
    // Keep the newest few; an error storm must not fill the screen.
    for (const old of this.items.slice(0, -3)) this.dismiss(old.id);
    this.items = [...this.items, { id, tone, message, toChanges: stays }];
    if (!stays && (tone !== "error" || message.length <= LONG_MESSAGE)) {
      this.timers.set(
        id,
        setTimeout(() => this.dismiss(id), LIFETIME_MS[tone]),
      );
    }
    return id;
  }
}

export const toasts = new ToastStore();
