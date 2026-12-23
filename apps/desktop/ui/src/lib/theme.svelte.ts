import * as api from "./api";
import { toasts } from "./stores/toast.svelte";
import type { Theme } from "./types";

/**
 * Dark (default) or light, applied as `data-theme` on `<html>` and persisted
 * as the Store setting `theme`. `init` runs once in main.ts before the app is
 * mounted, so the first paint already has the stored theme.
 */
class ThemeStore {
  current = $state<Theme>("dark");

  apply(next: Theme): void {
    this.current = next;
    if (typeof document !== "undefined") document.documentElement.dataset.theme = next;
  }

  /** Reads the stored theme; anything unreadable or unknown means dark. */
  async init(): Promise<void> {
    try {
      this.apply((await api.getSetting("theme")) === "light" ? "light" : "dark");
    } catch {
      this.apply("dark");
    }
  }

  /** Switches at once and stores it; a failed write switches back. */
  async set(next: Theme): Promise<void> {
    const previous = this.current;
    this.apply(next);
    try {
      await api.setSetting("theme", next);
    } catch (e) {
      this.apply(previous);
      toasts.error(e);
    }
  }
}

export const theme = new ThemeStore();
