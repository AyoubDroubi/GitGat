import * as api from "./api";
import { toasts } from "./stores/toast.svelte";
import type { Theme } from "./types";

/** localStorage key read by public/theme-boot.js before the first paint. */
export const THEME_CACHE_KEY = "barrage-gate.theme";

/**
 * Dark (default) or light, applied as `data-theme` on `<html>` and persisted
 * as the Store setting `theme` (the source of truth). Every applied theme is
 * mirrored to localStorage so theme-boot.js can set it before the first
 * paint; `init` then reconciles with the Store in the background.
 */
class ThemeStore {
  current = $state<Theme>("dark");

  /** Increases with every `set`, so only the newest write may revert. */
  private seq = 0;

  apply(next: Theme): void {
    this.current = next;
    if (typeof document !== "undefined") document.documentElement.dataset.theme = next;
    try {
      localStorage.setItem(THEME_CACHE_KEY, next);
    } catch {
      // No storage (private mode, quota): the Store still has it.
    }
  }

  /** Reads the stored theme; anything unreadable or unknown means dark. */
  async init(): Promise<void> {
    const seq = this.seq;
    let next: Theme;
    try {
      next = (await api.getSetting("theme")) === "light" ? "light" : "dark";
    } catch {
      next = "dark";
    }
    // A choice the user made while this read was in flight wins.
    if (seq === this.seq) this.apply(next);
  }

  /** Switches at once and stores it; a failed write switches back unless a newer choice came since. */
  async set(next: Theme): Promise<void> {
    const seq = ++this.seq;
    const previous = this.current;
    this.apply(next);
    try {
      await api.setSetting("theme", next);
    } catch (e) {
      if (seq !== this.seq) return;
      this.apply(previous);
      toasts.error(e);
    }
  }
}

export const theme = new ThemeStore();
