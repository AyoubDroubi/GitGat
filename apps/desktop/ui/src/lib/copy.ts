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

/** Copies where several files are, one in each line. */
export function copyPaths(paths: string[], full = false): void {
  const root = repo.summary?.root;
  if (full && !root) return;
  const lines = paths.map((p) => (full && root ? fullPath(root, p) : p));
  void copyText(lines.join("\n"), `${paths.length} ${full ? "full paths" : "paths"} copied`);
}

/** What every file has in its menu; an asset has one more. */
export function pathItems(path: string): MenuItem[] {
  const unreal = unrealPath(path);
  return [
    { label: "Copy path", keys: "Ctrl+C", run: () => copyPath(path) },
    { label: "Copy full path", keys: "Ctrl+Shift+C", run: () => copyPath(path, true) },
    ...(unreal ? [{ label: "Copy Unreal path", run: () => void copyText(unreal, "Unreal path copied") }] : []),
  ];
}

/**
 * What Unreal calls an asset, or null for what is not in a content folder. The
 * first `Content` counts: below it the name is only a folder.
 */
export function unrealPath(path: string): string | null {
  const found = /^((?:[^/]+\/)*?)Content\/(.+)\.(?:uasset|umap)$/i.exec(path);
  if (!found) return null;
  const folders = found[1].split("/").filter(Boolean);
  const isPlugin = folders.slice(0, -1).some((f) => f.toLowerCase() === "plugins");
  return `/${isPlugin ? folders.at(-1) : "Game"}/${found[2]}`;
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
