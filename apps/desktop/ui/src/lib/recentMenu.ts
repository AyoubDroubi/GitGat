import { tick } from "svelte";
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
  { label: "Remove from recents", keys: r.exists ? "Delete" : undefined, run: () => void repo.removeRecent(r.path) },
];

/** The menu and Ctrl+C for a list whose rows carry the index of their recent repository. */
export function recentMenu(list: HTMLElement, open: (r: RecentEntry) => unknown): () => void {
  const recentOf = (e: Element) => repo.recents[Number(e.closest<HTMLElement>("[data-recent]")?.dataset.recent)];
  const stopMenu = menuOn(list, "[data-recent]", (row) => {
    const r = recentOf(row);
    return r ? { items: itemsOf(r, open) } : null;
  });
  // A row without its folder is reached by the first button that works.
  const stops = () =>
    [...list.querySelectorAll("[data-recent]")].flatMap((row) => row.querySelector<HTMLElement>("button:not(:disabled)") ?? []);
  const move = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || !(e.target instanceof Element)) return false;
    const row = e.target.closest("[data-recent]");
    const all = stops();
    const at = all.findIndex((b) => b.closest("[data-recent]") === row);
    const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: all.length - 1 }[e.key];
    if (!row || to === undefined) return false;
    e.preventDefault();
    all[Math.max(0, Math.min(to, all.length - 1))]?.focus();
    return true;
  };
  const remove = async (row: Element) => {
    const index = Number((row as HTMLElement).dataset.recent);
    await repo.removeRecent(recentOf(row).path);
    await tick();
    const all = stops();
    all[Math.min(index, all.length - 1)]?.focus();
  };
  const onKeydown = (e: KeyboardEvent) => {
    if (move(e)) return;
    if (e.key === "Delete" && !e.repeat && e.target instanceof Element && e.target.matches(".recent")) {
      e.preventDefault();
      void remove(e.target.closest("[data-recent]")!);
      return;
    }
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
