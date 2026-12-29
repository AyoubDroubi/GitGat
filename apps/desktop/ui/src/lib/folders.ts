import type { ChangeEntry } from "./types";

/** A row of the changed files, grouped by folder. */
export type FolderRow =
  | {
      t: "folder";
      key: string;
      name: string;
      /** The level whose actors these are; `null` for a folder. */
      actorsOf: string | null;
      /** Everything below it, also what is folded. */
      files: ChangeEntry[];
      open: boolean;
    }
  | { t: "file"; entry: ChangeEntry; depth: 1 | 2 };

const folderOf = (path: string) => path.slice(0, path.lastIndexOf("/") + 1);
const nameOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const isActor = (e: ChangeEntry) => !!e.level && e.path.includes("/__ExternalActors__/");
const order = new Intl.Collator("en", { numeric: true });

/**
 * Folders by name with their whole path, each with its own files. The actors
 * of a level have names nobody can read: they stand together below the level.
 */
export function byFolder(entries: ChangeEntry[], isOpen: (key: string, isActors: boolean) => boolean): FolderRow[] {
  const folders = new Map<string, { files: ChangeEntry[]; actors: Map<string, ChangeEntry[]> }>();
  for (const e of entries) {
    const level = isActor(e) ? e.level! : null;
    const name = folderOf(level ?? e.path);
    let folder = folders.get(name);
    if (!folder) folders.set(name, (folder = { files: [], actors: new Map() }));
    if (level === null) folder.files.push(e);
    else if (folder.actors.has(level)) folder.actors.get(level)!.push(e);
    else folder.actors.set(level, [e]);
  }
  const out: FolderRow[] = [];
  for (const [name, { files, actors }] of [...folders].sort(([a], [b]) => order.compare(a, b))) {
    const open = isOpen(name, false);
    const all = [...files, ...[...actors.values()].flat()];
    out.push({ t: "folder", key: name, name: name.slice(0, -1) || "Top folder", actorsOf: null, files: all, open });
    if (!open) continue;
    const group = (level: string, label: string) => {
      const of = actors.get(level);
      if (!of) return;
      actors.delete(level);
      const isShown = isOpen(level, true);
      out.push({ t: "folder", key: level, name: label, actorsOf: level, files: of, open: isShown });
      if (isShown) for (const entry of of) out.push({ t: "file", entry, depth: 2 });
    };
    for (const entry of files) {
      out.push({ t: "file", entry, depth: 1 });
      group(entry.path, "Level actors");
    }
    // The level itself has no change.
    for (const level of [...actors.keys()].sort(order.compare)) group(level, `Actors of ${nameOf(level).replace(/\.umap$/i, "")}`);
  }
  return out;
}

/** The files of the rows, in their order. */
export const filesIn = (rows: FolderRow[]) => rows.flatMap((r) => (r.t === "file" ? [r.entry] : []));
