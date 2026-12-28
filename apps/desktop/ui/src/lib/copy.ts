import { letterOf } from "./keys";
import type { MenuItem } from "./menu";
import { repo } from "./stores/repo.svelte";
import { toasts } from "./stores/toast.svelte";

/** Copies `text` and says so with `done`, or that it could not. */
export async function copyText(text: string, done: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    toasts.success(done);
    return true;
  } catch {
    toasts.error({ message: "Could not copy to the clipboard" });
    return false;
  }
}

/** Where a file of the repository is on this computer, as Windows writes it. */
export function fullPath(root: string, path: string): string {
  return `${root.replaceAll("/", "\\").replace(/\\$/, "")}\\${path.replaceAll("/", "\\")}`;
}

/** Copies where a file of the open repository is: from its root, or in full. */
export function copyPath(path: string, full = false): void {
  const root = repo.summary?.root;
  if (full && !root) return;
  void copyText(full && root ? fullPath(root, path) : path, full ? "Full path copied" : "Path copied");
}

/** The two entries that every file has in its menu. */
export const pathItems = (path: string): MenuItem[] => [
  { label: "Copy path", keys: "Ctrl+C", run: () => copyPath(path) },
  { label: "Copy full path", keys: "Ctrl+Shift+C", run: () => copyPath(path, true) },
];

/** What Unreal calls an asset, or null for what is not one of its content folders. */
export function unrealPath(path: string): string | null {
  const asset = /^(.+)\.(?:uasset|umap)$/i.exec(path)?.[1];
  if (!asset) return null;
  const game = /^Content\/(.+)$/i.exec(asset);
  if (game) return `/Game/${game[1]}`;
  const plugin = /^Plugins\/(?:.+?\/)?([^/]+)\/Content\/(.+)$/i.exec(asset);
  return plugin ? `/${plugin[1]}/${plugin[2]}` : null;
}

/**
 * Whether a key press asks to copy the row it is on: the path or id with Ctrl+C
 * ("short"), the full path with Shift too ("full"). Selected text goes first.
 */
export function copyKey(e: KeyboardEvent): "short" | "full" | null {
  if (!e.ctrlKey || e.altKey || e.metaKey || letterOf(e) !== "c") return null;
  if (!getSelection()?.isCollapsed && getSelection()?.toString()) return null;
  return e.shiftKey ? "full" : "short";
}
