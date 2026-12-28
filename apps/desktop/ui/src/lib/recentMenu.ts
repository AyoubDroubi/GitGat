import { copyKey, copyText } from "./copy";
import { menuOn, type MenuEntry } from "./menu";
import { repo } from "./stores/repo.svelte";
import type { RecentEntry } from "./types";

const copy = (r: RecentEntry) => void copyText(r.path.replaceAll("/", "\\"), "Full path copied");

const itemsOf = (r: RecentEntry, open: (r: RecentEntry) => unknown): MenuEntry[] => [
  r.exists && {
    label: "Open",
    keys: "Enter",
    why: repo.opening ? "A repository is being opened" : undefined,
    run: () => void open(r),
  },
  !r.exists && {
    label: "Locate…",
    why: repo.opening ? "A repository is being opened" : undefined,
    run: () => void repo.locate(r.path),
  },
  "line",
  // Without the folder its button cannot have the focus, so no key either.
  { label: "Copy full path", keys: r.exists ? "Ctrl+C" : undefined, run: () => copy(r) },
  "line",
  { label: "Remove from recents", run: () => void repo.removeRecent(r.path) },
];

/** The menu and Ctrl+C for a list whose rows carry the index of their recent repository. */
export function recentMenu(list: HTMLElement, open: (r: RecentEntry) => unknown): () => void {
  const recentOf = (e: Element) => repo.recents[Number(e.closest<HTMLElement>("[data-recent]")?.dataset.recent)];
  const stopMenu = menuOn(list, "[data-recent]", (row) => {
    const r = recentOf(row);
    return r ? { items: itemsOf(r, open) } : null;
  });
  const onKeydown = (e: KeyboardEvent) => {
    if (copyKey(e) !== "short" || !(e.target instanceof Element) || !e.target.matches(".recent")) return;
    e.preventDefault();
    copy(recentOf(e.target));
  };
  list.addEventListener("keydown", onKeydown);
  return () => {
    stopMenu();
    list.removeEventListener("keydown", onKeydown);
  };
}
