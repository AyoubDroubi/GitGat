import type { ApiErrorData } from "../types";

export type ToastTone = "error" | "info" | "success";

export interface ToastItem {
  id: number;
  tone: ToastTone;
  message: string;
}

const LIFETIME_MS = { error: 8000, info: 4000, success: 4000 } as const;

class ToastStore {
  items = $state<ToastItem[]>([]);
  private next = 1;
  private timers = new Map<number, ReturnType<typeof setTimeout>>();

  /** Shows an error's `message` (never its kind or a debug dump). */
  error(e: ApiErrorData | unknown): void {
    const message =
      typeof e === "object" && e !== null && typeof (e as ApiErrorData).message === "string"
        ? (e as ApiErrorData).message
        : String(e);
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
