import type { ApiErrorData } from "../types";

export type ToastTone = "error" | "info" | "success";

export interface ToastItem {
  id: number;
  tone: ToastTone;
  message: string;
}

const LIFETIME_MS = { error: 8000, info: 4000, success: 4000 } as const;
/** An identical error (same kind and message) within this window shows once. */
export const ERROR_DEDUP_MS = 10_000;

class ToastStore {
  items = $state<ToastItem[]>([]);
  private next = 1;
  private timers = new Map<number, ReturnType<typeof setTimeout>>();
  /** `kind|message` → when it was last shown (ms). */
  private recentErrors = new Map<string, number>();

  /**
   * Shows an error's `message` (never its kind or a debug dump). Repeats of
   * the same kind and message within 10 s (a failing watcher-driven refresh
   * every second) are dropped.
   */
  error(e: ApiErrorData | unknown): void {
    const message =
      typeof e === "object" && e !== null && typeof (e as ApiErrorData).message === "string"
        ? (e as ApiErrorData).message
        : String(e);
    const kind =
      typeof e === "object" && e !== null && typeof (e as ApiErrorData).kind === "string"
        ? (e as ApiErrorData).kind
        : "";
    const key = `${kind}|${message}`;
    const now = Date.now();
    const last = this.recentErrors.get(key);
    if (last !== undefined && now - last < ERROR_DEDUP_MS) return;
    for (const [k, at] of this.recentErrors) if (now - at >= ERROR_DEDUP_MS) this.recentErrors.delete(k);
    this.recentErrors.set(key, now);
    this.push("error", message);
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
    this.items = this.items.filter((x) => x.id !== id);
  }

  clear(): void {
    for (const t of this.timers.values()) clearTimeout(t);
    this.timers.clear();
    this.recentErrors.clear();
    this.items = [];
  }

  private push(tone: ToastTone, message: string): void {
    const id = this.next++;
    // Keep the newest few; an error storm must not fill the screen.
    this.items = [...this.items.slice(-3), { id, tone, message }];
    this.timers.set(
      id,
      setTimeout(() => this.dismiss(id), LIFETIME_MS[tone]),
    );
  }
}

export const toasts = new ToastStore();
