<script lang="ts">
  import { firstClick } from "../lib/clicks";
  import { tick, untrack } from "svelte";
  import CommitWarnings from "../lib/components/CommitWarnings.svelte";
  import CommitBox from "../lib/components/CommitBox.svelte";
  import { drafts } from "../lib/stores/drafts.svelte";
  import CompareCard from "../lib/components/CompareCard.svelte";
  import DiffView, { type LineWork } from "../lib/components/DiffView.svelte";
  import EmptyState from "../lib/components/EmptyState.svelte";
  import NoRepository from "../lib/components/NoRepository.svelte";
  import FileRow from "../lib/components/FileRow.svelte";
  import type { RowLock } from "../lib/components/FileRow.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import Splitter from "../lib/components/Splitter.svelte";
  import TopBar from "../lib/components/TopBar.svelte";
  import VirtualList from "../lib/components/VirtualList.svelte";
  import UnfinishedNotice from "../lib/components/UnfinishedNotice.svelte";
  import AssetsNotice from "../lib/components/AssetsNotice.svelte";
  import LfsNotice from "../lib/components/LfsNotice.svelte";
  import IgnoreBackDialog from "../lib/components/IgnoreBackDialog.svelte";
  import MergeNotice from "../lib/components/MergeNotice.svelte";
  import NoIgnoreNotice from "../lib/components/NoIgnoreNotice.svelte";
  import ConflictPane from "../lib/components/ConflictPane.svelte";
  import LockabilityBanner from "../lib/components/LockabilityBanner.svelte";
  import { copyKey, copyPath, copyPaths, pathItems } from "../lib/copy";
  import { suggestSummary } from "../lib/commitWords";
  import { commitHelp } from "../lib/stores/commitHelp.svelte";
  import type { FolderRow } from "../lib/folders";
  import { splitPath } from "../lib/format";
  import { letterOf } from "../lib/keys";
  import { menuOn, type MenuEntry } from "../lib/menu";
  import { explorerItem, openItem } from "../lib/outside";
  import { isRestorable, leftOverStep } from "../lib/messages";
  import { recentMenu } from "../lib/recentMenu";
  import { route } from "../lib/route.svelte";
  import { elsewhere } from "../lib/stores/elsewhere.svelte";
  import { changes } from "../lib/stores/changes.svelte";
  import type { Selection } from "../lib/stores/changes.svelte";
  import { historyItem } from "../lib/stores/finder.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import { toasts } from "../lib/stores/toast.svelte";
  import { view } from "../lib/view.svelte";
  import WhyIgnoredDialog from "../lib/components/WhyIgnoredDialog.svelte";
  import { ignored } from "../lib/stores/ignored.svelte";
  import type { AffectedFile, ChangeEntry, DiffLine, IgnoredRow, IgnoreTarget, Side } from "../lib/types";

  type Item =
    | { t: "header"; side: Side; label: string; count: number; total: number }
    | { t: "row"; side: Side; entry: ChangeEntry; depth: 0 | 1 | 2 }
    | { t: "folder"; side: Side; folder: Extract<FolderRow, { t: "folder" }> }
    | { t: "ignoredHeader"; files: number; more: number }
    | { t: "ignored"; row: IgnoredRow };

  /** Row pitch: 44 px row + 2 px gap. */
  const ROW = 46;
  /** Rows in view, for PageUp and PageDown. */
  let inView = 1;

  let filterInput: HTMLInputElement | undefined = $state();
  let listEl: HTMLDivElement | undefined = $state();
  let list: { scrollToIndex(i: number): void } | undefined = $state();
  let diffView: { focusBody(): void } | undefined = $state();
  let dialog: HTMLDialogElement | undefined = $state();
  let cancelButton: HTMLButtonElement | undefined = $state();
  let discardTargets = $state<string[]>([]);
  /** What git puts in place of the edits: what is staged, where something is. */
  const discardBrings = $derived.by(() => {
    const staged = changes.staged.filter((e) => discardTargets.includes(e.path)).length;
    if (staged === 0) return "the last committed version";
    return staged === discardTargets.length
      ? "the version you staged"
      : "the version you staged, or by the last committed one where nothing is staged";
  });
  /** The dialog is about left-over files, not about the person's edits. */
  let restoring = $state(false);
  let commitDialog: HTMLDialogElement | undefined = $state();
  let commitCancel: HTMLButtonElement | undefined = $state();
  let commitLeftOver = $state<AffectedFile[]>([]);
  let resolveDialog: HTMLDialogElement | undefined = $state();
  let resolveCancel: HTMLButtonElement | undefined = $state();
  /** The file with a conflict that the open question is about. */
  let resolving = $state<ChangeEntry | null>(null);
  let answerCommit: ((go: boolean) => void) | null = null;

  const items = $derived.by<Item[]>(() => {
    const out: Item[] = [];
    const files = (side: Side) => {
      if (!changes.grouped) for (const entry of changes[side]) out.push({ t: "row", side, entry, depth: 0 });
      else
        for (const r of changes.grouped[side])
          out.push(r.t === "file" ? { t: "row", side, entry: r.entry, depth: r.depth } : { t: "folder", side, folder: r });
    };
    // Headers only once a status exists: no "Changes · 0" while loading.
    if (!changes.view) return out;
    if (changes.staged.length > 0) {
      out.push({ t: "header", side: "staged", label: "Staged", count: changes.staged.length, total: changes.stagedTotal });
      files("staged");
    }
    out.push({ t: "header", side: "unstaged", label: "Changes", count: changes.unstaged.length, total: changes.unstagedTotal });
    files("unstaged");
    if (ignored.shown && ignored.view) {
      const { files, rowCount, rows } = ignored.view;
      out.push({ t: "ignoredHeader", files, more: rowCount - rows.length });
      for (const row of ignored.rows(changes.filter)) out.push({ t: "ignored", row });
    }
    return out;
  });

  const folderKey = (side: Side, key: string) => `folder:${side}:${key}`;
  const itemKey = (i: Item) =>
    i.t === "header" ? `header:${i.side}` : i.t === "row" ? `${i.side}:${i.entry.path}` : i.t === "folder" ? folderKey(i.side, i.folder.key) : i.t === "ignored" ? `ignored:${i.row.path}` : "header:ignored";
  const nameOf = (path: string) => path.slice(path.lastIndexOf("/", path.length - 2) + 1);

  // Another status can mean other ignored files.
  $effect(() => {
    void changes.view;
    untrack(() => {
      if (ignored.shown) void ignored.load();
    });
  });

  /** Recents offered on the no-repository screen (existing folders only). */
  /** They are committed too. */
  const hiddenStaged = $derived(changes.stagedTotal - changes.staged.length);
  let recentList: HTMLUListElement | undefined = $state();
  $effect(() => {
    if (recentList) return recentMenu(recentList, (r) => repo.open(r.path));
  });
  const openableRecents = $derived(repo.recents.filter((r) => r.exists).slice(0, 5));
  const selectedEntry = $derived(changes.entry(changes.selected));
  const lockability = $derived(changes.view?.lockability);
  const stagedLockable = $derived(
    (changes.view?.entries ?? []).filter((e) => e.staged !== null && e.lockable).length,
  );

  const owner = $derived(selectedEntry?.lockOwner ?? null);
  const ownerFirst = $derived(owner?.name.split(" ")[0] ?? "");

  const isAsset = (path: string | undefined) => /\.(uasset|umap)$/i.test(path ?? "");

  function letter(e: ChangeEntry, side: Side): string {
    if (e.conflicted && side === "unstaged") return "U";
    return (side === "staged" ? e.staged : e.unstaged) ?? "";
  }

  function lockOf(e: ChangeEntry): RowLock | null {
    if (e.lockOwner) return { state: "theirs", owner: e.lockOwner.name, age: e.lockOwner.age };
    if (e.lockable) return { state: "lockable" };
    return null;
  }

  const LOCKED = "git can't do this until the file index.lock is gone";

  function blocked(e: ChangeEntry, side: Side): string | null {
    if (changes.gitLocked) return LOCKED;
    if (side === "unstaged" && e.lockOwner) {
      return `Cannot stage — locked by ${e.lockOwner.name.split(" ")[0]}`;
    }
    return null;
  }

  /** Why the selected file cannot be discarded. */
  const noDiscard = $derived(
    changes.gitLocked
      ? LOCKED
      : selectedEntry?.conflicted
        ? "git can't discard a file with a conflict: resolve it first"
        : selectedEntry?.unstaged === "?"
          ? "Untracked files are never discarded"
          : null,
  );
  const selectedLeftOver = $derived(changes.selected ? changes.leftOver.get(changes.selected.path) : undefined);

  const several = $derived(new Set(changes.several.map((e) => e.path)));
  const isSelected = (side: Side, path: string) =>
    changes.selected?.side === side && (several.size > 0 ? several.has(path) : changes.selected.path === path);

  /** Not staged together with others: a lock, or a conflict that needs a question of its own. */
  const staysOut = (e: ChangeEntry) => changes.selected?.side === "unstaged" && (e.conflicted || blocked(e, "unstaged") !== null);
  const severalToToggle = $derived(changes.several.filter((e) => !staysOut(e)).length);
  /** Of the selected files, those whose edits can be replaced by the last commit. */
  const severalToDiscard = $derived(
    changes.selected?.side === "unstaged"
      ? changes.several.filter((e) => !e.conflicted && e.unstaged !== "?" && !changes.leftOver.has(e.path)).map((e) => e.path)
      : [],
  );
  const files = (n: number) => `${n} ${n === 1 ? "file" : "files"}`;

  async function toggleSeveral() {
    await changes.toggleSeveral(staysOut);
    await tick();
    const active = document.activeElement;
    if (active === null || active === document.body || listEl?.contains(active)) await focusSelected(changes.selected);
  }

  /** Enter on a file goes into its changes; Escape comes back. */
  function onDiffKeydown(e: KeyboardEvent) {
    if (e.key !== "Escape" || e.defaultPrevented) return;
    e.preventDefault();
    void focusSelected(changes.selected);
  }

  function selectRow(e: MouseEvent, sel: Selection) {
    if (e.shiftKey) changes.extendTo(sel);
    else if (e.ctrlKey || e.metaKey) changes.toggleMark(sel);
    else changes.select(sel);
  }

  async function focusSelected(sel: Selection | null) {
    if (!sel) return;
    const index = items.findIndex((i) => i.t === "row" && i.side === sel.side && i.entry.path === sel.path);
    if (index >= 0) list?.scrollToIndex(index);
    await tick();
    const rows = listEl?.querySelectorAll<HTMLElement>("[data-key]") ?? [];
    for (const r of rows) {
      if (r.dataset.key === `${sel.side}:${sel.path}`) {
        r.querySelector<HTMLElement>("[data-row-button]")?.focus();
        return;
      }
    }
  }

  /** Puts the keyboard on a row of the list. A file is selected with it. */
  async function goTo(index: number) {
    const item = items[index];
    if (item?.t === "row") {
      const sel = { path: item.entry.path, side: item.side };
      changes.select(sel);
      return focusSelected(sel);
    }
    if (item?.t !== "folder") return;
    list?.scrollToIndex(index);
    await tick();
    const key = folderKey(item.side, item.folder.key);
    [...(listEl?.querySelectorAll<HTMLElement>("[data-folder]") ?? [])].find((e) => e.dataset.folder === key)?.focus();
  }

  /** Of the files in a folder, those that go along when it is staged. */
  const going = (side: Side, files: ChangeEntry[]) =>
    side === "staged" ? files : files.filter((e) => !e.conflicted && !blocked(e, "unstaged"));

  /** Stages or unstages what is in a folder. The keyboard stays at its place in the list. */
  async function toggleFolder({ side, folder }: Extract<Item, { t: "folder" }>) {
    const files = going(side, folder.files);
    if (files.length === 0 || changes.busy || changes.gitLocked) return;
    const key = folderKey(side, folder.key);
    // What was next to it by name: the section above grows by what is staged.
    const places = items.filter((i) => i.t === "folder" || i.t === "row").map(itemKey);
    const from = places.indexOf(key);
    const nearest = [...places.slice(from), ...places.slice(0, from).reverse()];
    await (side === "staged" ? changes.unstage(files.map((e) => e.path)) : changes.stageAll(files));
    await tick();
    const active = document.activeElement;
    if (active !== null && active !== document.body && !listEl?.contains(active)) return;
    const now = items.map(itemKey);
    const next = nearest.find((k) => now.includes(k));
    if (next !== undefined) await goTo(now.indexOf(next));
  }

  /** The keys of a list grouped by folder. `true`: it was one of them. */
  function onFolderKey(e: KeyboardEvent, on: HTMLElement): boolean {
    const key = on.dataset.folder ?? on.closest<HTMLElement>("[data-key]")?.dataset.key;
    const at = items.findIndex((i) => itemKey(i) === key);
    const item = items[at];
    if (!item || e.ctrlKey || e.altKey || e.metaKey) return false;
    if (item.t === "folder" && e.key === " ") {
      // Held down it would go on to folders that nobody looked at.
      if (!e.repeat) void toggleFolder(item);
      return true;
    }
    if (e.shiftKey) return false;
    if (e.key === "ArrowLeft") {
      if (item.t === "folder" && item.folder.open) changes.turn(item.side, item.folder.key);
      else {
        const isInGroup = item.t === "row" && item.depth === 2;
        let up = at - 1;
        const isAbove = (i: Item) => i.t === "folder" && (isInGroup || i.folder.actorsOf === null);
        while (up >= 0 && !isAbove(items[up])) up--;
        if (up >= 0 && !(item.t === "folder" && item.folder.actorsOf === null)) void goTo(up);
      }
      return true;
    }
    if (e.key === "ArrowRight") {
      if (item.t === "folder") {
        if (item.folder.open) void goTo(at + 1);
        else changes.turn(item.side, item.folder.key);
      }
      return true;
    }
    const by = stepOf(e.key);
    if (by === 0) return false;
    const places = items.flatMap((i, n) => (i.t === "folder" || i.t === "row" ? [n] : []));
    void goTo(places[Math.min(places.length - 1, Math.max(0, places.indexOf(at) + by))]);
    return true;
  }

  /** How many rows a key goes on; 0 for any other key. */
  function stepOf(key: string): number {
    if (key === "ArrowDown") return 1;
    if (key === "ArrowUp") return -1;
    if (key === "PageDown") return Math.max(1, inView - 1);
    if (key === "PageUp") return -Math.max(1, inView - 1);
    return key === "Home" ? -Infinity : key === "End" ? Infinity : 0;
  }

  // What the filter hides is not marked: its diff would stand beside a list without it.
  $effect(() => {
    void changes.filter;
    untrack(() => {
      if (changes.selected && !changes.entry(changes.selected)) changes.select(null);
    });
  });

  // Another repository has another name, other messages and another template.
  $effect(() => {
    const generation = repo.summary?.generation;
    untrack(() => {
      commitHelp.reset();
      if (generation !== undefined) void commitHelp.load();
    });
  });

  async function commit(message: string): Promise<boolean> {
    const box = draft;
    const sent = box.summary + box.description;
    const done = await changes.commit(message, confirmLeftOver);
    if (done) void commitHelp.load();
    await tick();
    const active = document.activeElement;
    // On to the next file, unless the person went elsewhere meanwhile.
    const typedOn = box.summary + box.description !== sent;
    if (done && !typedOn && (active === document.body || active?.closest("form[aria-label=Commit]"))) await focusSelected(changes.selected);
    return done;
  }

  /** For `@` in the message: what is staged goes first. */
  const namedPaths = $derived([...(changes.view?.entries ?? [])].sort((a, b) => Number(b.staged !== null) - Number(a.staged !== null)).map((e) => e.path));

  /** An asset that Unreal Editor can compare. */
  const compared = $derived.by(() => {
    // Asked again whenever the diff was read again.
    void changes.diff;
    const sel = changes.selected;
    return sel && /\.uasset$/i.test(sel.path) ? { type: sel.side, path: sel.path } : null;
  });

  /** The two versions that the diff compares. */
  const pictures = $derived.by(() => {
    const sel = changes.selected;
    if (!sel) return null;
    const { path, side } = sel;
    const old = selectedEntry?.renamedFrom ?? path;
    return side === "staged"
      ? { before: { path: old, at: "HEAD" }, now: { path, at: "index" } }
      : { before: { path, at: "index" }, now: { path, at: "folder" } };
  });

  /** Stages or unstages one row. The keyboard goes where the mark goes. */
  async function toggleRow(sel: Selection) {
    changes.select(sel);
    await changes.toggle(sel);
    await tick();
    // Only if nobody went elsewhere meanwhile: the row that left took the focus with it.
    const active = document.activeElement;
    if (active === null || active === document.body || listEl?.contains(active)) await focusSelected(changes.selected);
  }

  /** The row that an element is in, as the last status has it. */
  function rowOf(element: Element): { side: Side; entry: ChangeEntry } | null {
    const key = element.closest<HTMLElement>("[data-key]")?.dataset.key;
    const item = items.find((i) => i.t === "row" && `${i.side}:${i.entry.path}` === key);
    return item?.t === "row" ? item : null;
  }

  function menuOf({ side, entry }: { side: Side; entry: ChangeEntry }): MenuEntry[] {
    const { path } = entry;
    const isGone = entry.unstaged === "D" || (entry.staged === "D" && entry.unstaged === null);
    const isFresh = entry.unstaged === "?" || entry.staged === "A";
    const place: MenuEntry[] = [!isGone && openItem(path), explorerItem(path), !isFresh && historyItem(path), "line", ...pathItems(path)];
    const why = changes.gitLocked
      ? "git is locked by index.lock"
      : changes.busy
        ? "Another action is still running"
        : undefined;
    if (side === "staged") {
      return [{ label: "Unstage", keys: "Space", why, run: () => void toggleRow({ path, side }) }, "line", ...place];
    }
    const whyNot = why ?? (entry.lockOwner ? `Locked by ${entry.lockOwner.name.split(" ")[0]}` : undefined);
    return [
      personalItem(path, why),
      entry.conflicted
        ? { label: "Mark as resolved…", keys: "Space", why: whyNot, run: () => void askResolve(entry) }
        : { label: "Stage", keys: "Space", why: whyNot, run: () => void toggleRow({ path, side }) },
      // What a switch left behind has its own way back, in the notice above the list.
      !entry.conflicted &&
        entry.unstaged !== "?" &&
        !changes.leftOver.has(path) && { label: "Discard changes…", danger: true, why, run: () => void askDiscard([path]) },
      ignoreItem([path], why),
      "line",
      ...place,
    ];
  }

  /** Settings of one person: each has their own, so they stay out of the repository. */
  function personalItem(path: string, why: string | undefined): MenuEntry {
    const entry = changes.unstaged.find((e) => e.path === path);
    if (entry?.unstaged !== "?") return null;
    const target: IgnoreTarget | null = /\.user$/i.test(path)
      ? "kind"
      : /(^|\/)\.(vscode|idea)\/[^/]+$/.test(path)
        ? "folder"
        : /(^|\/)(\.(vscode|idea)\/|\.claude\/settings\.local\.json$)/.test(path)
          ? "file"
          : null;
    return target && { label: "Ignore only on this computer", why, run: () => void changes.ignore([path], target, true) };
  }

  /** Ignoring does something only for files that Git does not hold. */
  function ignoreItem(paths: string[], why: string | undefined): MenuEntry {
    const fresh = changes.unstaged.filter((e) => e.unstaged === "?").map((e) => e.path);
    if (!paths.every((path) => fresh.includes(path))) return null;
    const [first] = paths;
    const { name } = splitPath(first);
    const dot = name.lastIndexOf(".");
    const ending = dot > 0 && dot < name.length - 1 ? name.slice(dot) : null;
    const folder = first.slice(0, first.lastIndexOf("/") + 1);
    const count = ending === null ? 0 : fresh.filter((path) => path.endsWith(ending)).length;
    const isOne = paths.length === 1;
    const variants = (onlyHere: boolean): MenuEntry[] => {
      const entry = (label: string, target: IgnoreTarget): MenuEntry => ({
        label: onlyHere ? `${label}, only on this computer` : label,
        run: () => void changes.ignore(paths, target, onlyHere),
      });
      return [
        entry(isOne ? "This file" : `These ${files(paths.length)}`, "file"),
        isOne && ending !== null && entry(`All ${ending} files${onlyHere ? "" : ` (${count})`}`, "kind"),
        isOne && folder !== "" && entry(`Folder ${folder}`, "folder"),
      ];
    };
    return { label: "Ignore", why, items: [...variants(false), "line", ...variants(true)] };
  }

  function menuOfSeveral(path: string): MenuEntry[] {
    const why = changes.gitLocked
      ? "git is locked by index.lock"
      : changes.busy
        ? "Another action is still running"
        : undefined;
    const paths = changes.several.map((e) => e.path);
    const verb = changes.selected?.side === "staged" ? "Unstage" : "Stage";
    return [
      {
        label: severalToToggle > 0 ? `${verb} ${files(severalToToggle)}` : verb,
        keys: "Space",
        why: why ?? (severalToToggle === 0 ? "Locked or with a conflict" : undefined),
        run: () => void toggleSeveral(),
      },
      severalToDiscard.length > 0 && {
        label: `Discard changes to ${files(severalToDiscard.length)}…`,
        danger: true,
        why,
        run: () => void askDiscard(severalToDiscard),
      },
      changes.selected?.side === "unstaged" && ignoreItem(paths, why),
      "line",
      explorerItem(path),
      "line",
      { label: `Copy ${paths.length} paths`, keys: "Ctrl+C", run: () => copyPaths(paths) },
      { label: `Copy ${paths.length} full paths`, keys: "Ctrl+Shift+C", run: () => copyPaths(paths, true) },
    ];
  }

  $effect(() => {
    if (!listEl) return;
    return menuOn(listEl, "[data-row=file]", (element) => {
      const row = rowOf(element);
      if (!row) return null;
      if (row.side === changes.selected?.side && several.has(row.entry.path)) return { items: menuOfSeveral(row.entry.path) };
      changes.select({ path: row.entry.path, side: row.side });
      return { items: menuOf(row) };
    });
  });

  function onListKeydown(e: KeyboardEvent) {
    // Only rows navigate; section buttons (Stage all) keep their own keys.
    if (!(e.target instanceof HTMLElement) || !e.target.matches("[data-row-button], [data-folder]")) return;
    if (changes.grouped && onFolderKey(e, e.target)) {
      e.preventDefault();
      return;
    }
    if (e.target.matches("[data-folder]")) return;
    const copy = copyKey(e);
    const copied = copy && rowOf(e.target);
    if (copied) {
      e.preventDefault();
      if (several.has(copied.entry.path)) copyPaths([...several], copy === "full");
      else copyPath(copied.entry.path, copy === "full");
      return;
    }
    if (e.ctrlKey && !e.shiftKey && !e.altKey && letterOf(e) === "a") {
      e.preventDefault();
      const here = rowOf(e.target);
      if (here && !isSelected(here.side, here.entry.path)) changes.select({ path: here.entry.path, side: here.side });
      changes.selectSection();
      return;
    }
    if (e.key === "Escape" && several.size > 0) {
      e.preventDefault();
      changes.select(changes.selected);
      return;
    }
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const delta = stepOf(e.key);
    if (e.key === "Enter") diffView?.focusBody();
    else if (delta === 0) return;
    e.preventDefault();
    if (delta === 0) return;
    const rows = changes.rows();
    if (e.shiftKey) {
      void focusSelected(changes.extend(Math.max(-rows.length, Math.min(rows.length, delta))));
      return;
    }
    const next =
      delta === -Infinity ? changes.move(-rows.length) : delta === Infinity ? changes.move(rows.length) : changes.move(delta);
    void focusSelected(next);
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && ["k", "f"].includes(letterOf(e))) {
      e.preventDefault();
      filterInput?.focus();
      filterInput?.select();
    }
  }

  function stageAll(side: Side) {
    if (side === "staged") {
      void changes.unstage(changes.staged.map((e) => e.path));
    } else {
      void changes.stageAll(changes.unstaged.filter((e) => !blocked(e, "unstaged")));
    }
  }

  function markOf(path: string): string | null {
    const file = changes.leftOver.get(path);
    if (!file) return null;
    return file.state === "unknown" ? "Check first" : "Left over";
  }

  function show(which: HTMLDialogElement) {
    if (typeof which.showModal === "function") which.showModal();
    else which.setAttribute("open", "");
  }

  function hide(which: HTMLDialogElement | undefined) {
    if (!which) return;
    if (typeof which.close === "function") which.close();
    else which.removeAttribute("open");
  }

  /** The second step of a commit that contains left-over files. */
  async function confirmLeftOver(files: AffectedFile[]): Promise<boolean> {
    commitLeftOver = files;
    await tick();
    if (!commitDialog) {
      toasts.info("Nothing was committed: some staged files are left over. Commit on Changes to look at them.");
      return false;
    }
    const answered = new Promise<boolean>((resolve) => (answerCommit = resolve));
    show(commitDialog);
    commitCancel?.focus();
    return answered;
  }

  /** Also the answer to Escape (the dialog's close event): no commit. */
  function answer(go: boolean) {
    answerCommit?.(go);
    answerCommit = null;
    hide(commitDialog);
  }

  const merge = $derived(changes.view?.merging?.what === "merge" ? changes.view.merging : null);
  const root = $derived(repo.summary?.root ?? "");
  /** A merge has a message of its own: what the person had typed before is for another commit. */
  const draft = $derived(merge && repo.summary ? drafts.ofMerge(repo.summary, merge) : drafts.of(root));
  $effect(() => {
    if (changes.view && changes.view.root === root && !merge) drafts.mergeEnded(root);
  });
  // Another file was chosen in the list: the card goes.
  $effect(() => {
    void changes.selected;
    untrack(() => (changes.choosing = null));
  });

  /** Staging a file with a conflict tells git that it is solved: never without asking. */
  async function askResolve(entry: ChangeEntry) {
    resolving = entry;
    await tick();
    if (!resolveDialog) return;
    show(resolveDialog);
    resolveCancel?.focus();
  }

  async function confirmResolve() {
    const path = resolving?.path;
    hide(resolveDialog);
    resolving = null;
    if (!path) return;
    const here = repo.here();
    await toggleRow({ path, side: "unstaged" });
    if (here.isOpen()) changes.offerUnresolve(path);
  }

  async function askDiscard(paths: string[], leftOver = false) {
    discardTargets = paths;
    restoring = leftOver;
    await tick();
    if (!dialog) return;
    show(dialog);
    cancelButton?.focus();
  }

  /** Lines that were asked to go, and how the buttons called them. */
  let linesToDiscard = $state.raw<{ path: string; lines: DiffLine[]; what: string } | null>(null);
  let linesDialog: HTMLDialogElement | undefined = $state();
  let keepLines: HTMLButtonElement | undefined = $state();

  /** Only a changed text file that both sides have can go line by line. */
  const lineWork = $derived.by((): LineWork | null => {
    const sel = changes.selected;
    const entry = selectedEntry;
    if (!sel || !entry || entry.conflicted || changes.leftOver.has(sel.path)) return null;
    if ((sel.side === "staged" ? entry.staged : entry.unstaged) !== "M") return null;
    const { path } = sel;
    return {
      staged: sel.side === "staged",
      disabled: changes.busy || changes.gitLocked || changes.diffLoading,
      run: (to, lines, what) => {
        if (to === "discard") void askLines(path, lines, what);
        else void changes.changeLines(path, to, lines);
      },
    };
  });

  async function askLines(path: string, lines: DiffLine[], what: string) {
    linesToDiscard = { path, lines, what };
    await tick();
    if (!linesDialog) return;
    show(linesDialog);
    keepLines?.focus();
  }

  function discardLines() {
    const asked = linesToDiscard;
    hide(linesDialog);
    if (asked) void changes.changeLines(asked.path, "discard", asked.lines);
  }

  const closeDialog = () => hide(dialog);

  // A question asked about one repository must not be answered for another.
  $effect(() => {
    void repo.opened;
    untrack(() => {
      discardTargets = [];
      closeDialog();
      resolving = null;
      hide(resolveDialog);
      answer(false);
    });
  });

  async function confirmDiscard() {
    const paths = discardTargets;
    const leftOver = restoring;
    closeDialog();
    if (paths.length === 0) return;
    await (leftOver ? changes.restoreLeftOver(paths) : changes.discard(paths));
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

{#if !repo.summary}
  <NoRepository body="Open a local Git repository to see its changes, history and branches.">
    {#if openableRecents.length > 0}
      <section class="recent-list" aria-labelledby="changes-recent-label">
        <h3 id="changes-recent-label" class="recent-label">Recent</h3>
        <ul bind:this={recentList}>
          {#each openableRecents as r (r.path)}
            <li data-recent={repo.recents.indexOf(r)}>
              <button
                type="button"
                class="recent"
                disabled={repo.opening}
                title={r.path}
                onclick={() => void repo.open(r.path)}
              >
                <span class="recent-tile" aria-hidden="true">{r.name.slice(0, 1).toUpperCase()}</span>
                <span class="recent-text">
                  <bdi class="recent-name">{r.name}</bdi>
                  <bdi class="recent-path mono" dir="ltr">{r.path}</bdi>
                </span>
              </button>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  </NoRepository>
{:else}
  <div class="screen">
    <TopBar>
      <label class="filter">
        <Icon name="search" size={14} />
        <input
          bind:this={filterInput}
          bind:value={changes.filter}
          aria-label="Filter files"
          placeholder="Filter files"
          onkeydown={(e) => {
            if (e.key === "ArrowDown") {
              e.preventDefault();
              const first = changes.rows()[0] ?? null;
              changes.select(first);
              void focusSelected(first);
            }
            if (e.key !== "Escape") return;
            if (changes.filter) changes.filter = "";
            else void focusSelected(changes.selected ?? changes.move(1));
          }}
        />
        {#if changes.filter}
          <button
            type="button"
            class="clear"
            aria-label="Clear the filter"
            title="Clear the filter (Esc)"
            onclick={() => {
              changes.filter = "";
              filterInput?.focus();
            }}
          >
            <Icon name="close" size={12} />
          </button>
        {:else}
          <kbd>Ctrl K</kbd>
        {/if}
      </label>
    </TopBar>

    <div class="panes">
      <section
        class="list-pane"
        aria-label="Changed files"
        style:width={view.files === null ? undefined : `${view.files}px`}
      >
        <div class="notices">
          <LfsNotice />
          <AssetsNotice />
          <LockabilityBanner {lockability} />
          <MergeNotice />
          <NoIgnoreNotice />
          <IgnoreBackDialog />
          <WhyIgnoredDialog />
          <UnfinishedNotice onrestore={(paths) => void askDiscard(paths, true)} />
        </div>

        {#if !changes.view && changes.error}
          <div class="failed" role="alert">
            <EmptyState
              icon="alert"
              title="Can't read the repository status"
              body={changes.error}
              actionLabel="Try again"
              busy={changes.loading}
              onaction={() => void changes.refresh()}
            />
          </div>
        {:else if !changes.view}
          <div class="loading" aria-busy="true" aria-live="polite">
            <div class="loading-label">Reading status…</div>
            {#each [0, 1, 2, 3, 4] as i (i)}
              <div class="skeleton" aria-hidden="true">
                <span class="sk-box"></span>
                <span class="sk-letter"></span>
                <span class="sk-text">
                  <span class="sk-line" style:width="{[62, 48, 70, 40, 55][i]}%"></span>
                  <span class="sk-line short" style:width="{[34, 40, 28, 22, 36][i]}%"></span>
                </span>
              </div>
            {/each}
          </div>
        {:else if changes.total === 0 && !(ignored.shown && ignored.view)}
          <div class="clean">
            <EmptyState
              icon="changes"
              title="No changes"
              body={repo.head || repo.summary?.detachedAt
                ? "The working tree matches the last commit."
                : "There is nothing to commit."}
            />
          </div>
        {:else if changes.total > 0 && changes.staged.length + changes.unstaged.length === 0 && !(ignored.shown && ignored.rows(changes.filter).length > 0)}
          <div class="clean">
            <EmptyState
              icon="search"
              title={`No file matches "${changes.filter.trim()}"`}
              actionLabel="Show all files"
              onaction={() => (changes.filter = "")}
            />
            {#if !ignored.shown}
              <button type="button" class="link" onclick={() => ignored.show()}>Look in the ignored files too</button>
            {/if}
          </div>
        {:else}
          <label class="group-by"><input type="checkbox" bind:checked={view.folders} /> Group by folder</label>
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="list" bind:this={listEl} onkeydown={onListKeydown}>
            <VirtualList bind:this={list} {items} rowHeight={ROW} keyOf={itemKey} overscan={8} label="Changed files list" onrange={(first, last) => (inView = last - first)}>
              {#snippet row(item: Item)}
                {#if item.t === "header"}
                  <div class="section" data-row="header">
                    <span class="section-label">{item.label} · {item.count}{item.count < item.total ? ` of ${item.total}` : ""}{#if item.side === "unstaged" && changes.conflicts > 0}{" · "}
                        <span class="conflicts">{changes.conflicts} with conflicts</span>{/if}</span>
                    <div class="grow"></div>
                    {#if item.count > 0}
                      <button
                        type="button"
                        class="link"
                        disabled={changes.busy || changes.gitLocked}
                        title={changes.gitLocked ? LOCKED : item.side === "unstaged" && changes.conflicts > 0
                          ? "Files with conflicts are left out"
                          : undefined}
                        onclick={firstClick(() => stageAll(item.side))}
                      >
                        {item.side === "staged" ? "Unstage" : "Stage"}
                        {item.count < item.total ? `${item.count} shown` : "all"}
                      </button>
                    {/if}
                  </div>
                {:else if item.t === "folder"}
                  {@const { folder, side } = item}
                  {@const verb = side === "staged" ? "Unstage" : "Stage"}
                  <div class={["folder", folder.actorsOf !== null && "in-level"]} data-row="folder">
                    <button
                      type="button"
                      class="fold"
                      data-folder={folderKey(side, folder.key)}
                      aria-expanded={folder.open}
                      title={folder.actorsOf ?? folder.name}
                      onclick={() => changes.turn(side, folder.key)}
                    >
                      <span class="arrow" aria-hidden="true">{folder.open ? "▾" : "▸"}</span>
                      <bdi dir="ltr">{folder.name}</bdi>
                      <span class="count">{folder.files.length}<span class="sr-only"> {folder.files.length === 1 ? "file" : "files"}</span></span>
                    </button>
                    <button
                      type="button"
                      class="link"
                      tabindex="-1"
                      aria-label={folder.actorsOf === null ? `${verb} the folder ${folder.name}` : `${verb} the actors of ${nameOf(folder.actorsOf).replace(/\.umap$/i, "")}`}
                      title={changes.gitLocked ? LOCKED : going(side, folder.files).length === 0 ? "Locked or with a conflict" : undefined}
                      disabled={changes.busy || changes.gitLocked || going(side, folder.files).length === 0}
                      onclick={firstClick(() => void toggleFolder(item))}>{verb}</button
                    >
                  </div>
                {:else if item.t === "ignoredHeader"}
                  <div class="section" data-row="header">
                    <span class="section-label">Ignored · {item.files.toLocaleString("en")}{item.more > 0 ? `, the first ${ignored.view?.rows.length} rows` : ""}</span>
                    <div class="grow"></div>
                    <button type="button" class="link" aria-label="Hide the ignored files" onclick={() => ignored.hide()}>Hide</button>
                  </div>
                {:else if item.t === "ignored"}
                  <div class="ignored">
                    <span class="text">
                      <bdi class="mono" dir="ltr" title={item.row.path}>{nameOf(item.row.path)}</bdi>
                      <small>{#if item.row.path.endsWith("/")}{item.row.files === 1 ? "1 file" : `${item.row.files.toLocaleString("en")} files`}{:else}<bdi dir="ltr">{item.row.path.slice(0, -nameOf(item.row.path).length)}</bdi>{/if}</small>
                    </span>
                    <button type="button" class="link" aria-label={`Why is ${item.row.path} ignored?`} onclick={() => (ignored.asked = item.row)}>Why?</button>
                  </div>
                {:else}
                  <div class="row-wrap" data-row="file" data-key="{item.side}:{item.entry.path}">
                    <FileRow
                      path={item.entry.path}
                      status={letter(item.entry, item.side)}
                      side={item.side}
                      checked={item.side === "staged"}
                      selected={isSelected(item.side, item.entry.path)}
                      many={several.size > 0}
                      lock={lockOf(item.entry)}
                      changed={elsewhere.files.get(item.entry.path)}
                      renamedFrom={item.entry.renamedFrom}
                      depth={item.depth}
                      mark={markOf(item.entry.path)}
                      disabledReason={blocked(item.entry, item.side)}
                      onselect={(e) => selectRow(e, { path: item.entry.path, side: item.side })}
                      ontoggle={(bySpace) => {
                        const sel = { path: item.entry.path, side: item.side };
                        if (bySpace && several.size > 0 && isSelected(item.side, item.entry.path)) {
                          void toggleSeveral();
                          return;
                        }
                        if (item.side === "unstaged" && item.entry.conflicted) {
                          changes.select(sel);
                          void askResolve(item.entry);
                        } else void toggleRow(sel);
                      }}
                    />
                  </div>
                {/if}
              {/snippet}
            </VirtualList>
          </div>
        {/if}

        <CommitBox
          {draft}
          finish={merge ? "Finish merge" : null}
          stagedCount={changes.stagedTotal}
          branch={repo.summary.branch}
          busy={changes.committing}
          blocked={changes.gitLocked ? LOCKED : merge && changes.openConflicts > 0 ? "Solve the conflicts first" : null}
          suggestion={merge ? null : suggestSummary((changes.view?.entries ?? []).filter((e) => e.staged !== null))}
          help={commitHelp.value}
          onidentity={(name, email) => commitHelp.saveIdentity(name, email)}
          oncommit={commit}
          paths={namedPaths}
        >
          {#snippet status()}
            {#if repo.summary?.detachedAt}
              <div class="commit-status no-branch" role="note">
                <Icon name="alert" size={14} />
                <span>
                  No branch is checked out: this commit will belong to no branch.
                  <button type="button" class="inline-link" onclick={() => route.go("branches")}>Create a branch first</button>
                </span>
              </div>
            {/if}
            {#each changes.suspects.slice(0, 3) as s (s.path)}
              <div class="commit-status no-branch" role="note" aria-label={`Password in ${s.path}?`}>
                <Icon name="alert" size={14} />
                <span>
                  <bdi dir="ltr">{s.path}</bdi>
                  {s.secret === "name"
                    ? "looks like a file with passwords."
                    : s.secret === "password"
                      ? `seems to hold a password in line ${s.line}.`
                      : `seems to hold a secret key in line ${s.line}.`}
                  Once pushed, it must be replaced, not only deleted.
                  <button type="button" class="inline-link" onclick={firstClick(() => void changes.unstage([s.path]))}>Unstage</button>
                  <button type="button" class="inline-link" onclick={firstClick(() => changes.itIsFine(s.path))}>It is fine</button>
                </span>
              </div>
            {/each}
            {#if changes.suspects.length > 3}
              <div class="commit-status no-branch"><span>and {changes.suspects.length - 3} more files like these</span></div>
            {/if}
            <CommitWarnings />
            {#if hiddenStaged > 0}
              <div class="commit-status">
                <Icon name="search" size={14} />
                <span>{hiddenStaged} staged {hiddenStaged === 1 ? "file is" : "files are"} hidden by the filter</span>
              </div>
            {/if}
            {#if changes.stagedLeftOver > 0}
              <div class="commit-status no-branch" role="note" aria-label="Left-over files staged">
                <Icon name="alert" size={14} />
                <span>
                  {changes.stagedLeftOver}
                  {changes.stagedLeftOver === 1 ? "staged file is" : "staged files are"} left over from a {changes.view
                    ?.unfinished?.operation}. Committing would undo or repeat somebody's work.
                </span>
              </div>
            {/if}
            {#if stagedLockable > 0}
              <div class="commit-status">
                <Icon name="shield" size={14} />
                <span>
                  {stagedLockable} lockable {stagedLockable === 1 ? "file" : "files"} staged · lock service not
                  connected
                </span>
              </div>
            {/if}
            {#if changes.last}
              <div class="last-commit">
                Last commit: <bdi>{changes.last.summary}</bdi> ·
                <button type="button" class="inline-link" disabled={changes.busy || changes.gitLocked} onclick={firstClick(() => void changes.undoCommit())}>Undo</button>
              </div>
            {/if}
          {/snippet}
        </CommitBox>
      </section>

      <Splitter
        label="Width of the file list"
        value={view.files}
        min={300}
        pane="before"
        onchange={(w) => (view.files = w)}
      />

      {#snippet conflict()}
        {#if merge && selectedEntry}
          {@render versions(selectedEntry.path)}
        {:else}<div class="conflict-card" tabindex="-1" data-focus-target>
          <Icon name="alert" size={20} />
          <div class="conflict-text">
            <strong>This file has a conflict</strong>
            <span>
              {changes.view?.merging
                ? "Finish what is open in the program that started it. Gate offers no choice here: in a rebase, “mine” and “theirs” change places."
                : isAsset(selectedEntry?.path)
                ? "It was changed on both sides, and an Unreal asset can't be merged. Put the version you want to keep in the folder, then mark it as resolved."
                : "It was changed on both sides. Open it in an editor, choose what stays, save it, then mark it as resolved."}
            </span>
          </div>
        </div>{/if}
      {/snippet}

      {#snippet versions(path: string)}
        <ConflictPane {path} asset={isAsset(path)} mine={repo.summary?.branch ?? "This commit"} theirs={merge?.theirs ?? ""} />
      {/snippet}

      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <section class="diff-pane" aria-label="Diff" onkeydown={onDiffKeydown}>
        {#if merge && changes.choosing}
          {@render versions(changes.choosing)}
        {:else if changes.several.length > 0}
          <div class="several">
            <h2>{changes.several.length} files selected</h2>
            <p>
              {#if changes.selected?.side === "unstaged" && severalToToggle < changes.several.length}
                {files(changes.several.length - severalToToggle)} with a lock or a conflict can't be staged with the others.
              {:else}
                Select one file to see its changes.
              {/if}
            </p>
            <div>
              <button
                type="button"
                class="action"
                disabled={changes.busy || changes.gitLocked || severalToToggle === 0}
                title={changes.gitLocked ? LOCKED : undefined}
                onclick={() => void toggleSeveral()}
                >{changes.selected?.side === "staged" ? "Unstage" : "Stage"} {files(severalToToggle)}</button
              >
              {#if severalToDiscard.length > 0}
                <button
                  type="button"
                  class="action danger"
                  disabled={changes.busy || changes.gitLocked}
                  title={changes.gitLocked ? LOCKED : undefined}
                  onclick={() => void askDiscard(severalToDiscard)}>Discard {files(severalToDiscard.length)}…</button
                >
              {/if}
            </div>
          </div>
        {:else if changes.selected}
          {#snippet comparison()}
            {#if compared}<CompareCard target={compared} />{/if}
          {/snippet}
          <DiffView
            bind:this={diffView}
            bind:mode={view.diff}
            diff={changes.diff}
            path={changes.selected.path}
            loading={changes.diffLoading}
            fullLoading={changes.diffLoading && changes.diffFull === false}
            onshowfull={() => void changes.showFullDiff()}
            failed={changes.diffFailed}
            onretry={() => void changes.loadDiff(false)}
            instead={selectedEntry?.conflicted ? conflict : undefined}
            {lineWork}
            onspaces={() => void changes.loadDiff(changes.diffFull)}
            {pictures}
            renamedFrom={changes.selected.side === "staged" ? selectedEntry?.renamedFrom : null}
            compare={compared ? comparison : undefined}
          >
            {#snippet actions()}
              {#if merge && selectedEntry && merge.solved.includes(selectedEntry.path)}
                <button
                  type="button"
                  class="action"
                  disabled={changes.busy || changes.gitLocked}
                  onclick={() => selectedEntry && (changes.choosing = selectedEntry.path)}>Choose again</button
                >
              {/if}
              {#if changes.selected?.side === "staged"}
                <button
                  type="button"
                  class="action"
                  disabled={changes.busy || changes.gitLocked}
                  onclick={() => changes.selected && void changes.unstage([changes.selected.path])}>Unstage file</button
                >
              {:else}
                {#if selectedEntry?.conflicted && merge && isAsset(selectedEntry.path)}
                  <!-- One of the two versions: the card has the buttons. -->
                {:else if selectedEntry?.conflicted}
                  <button
                    type="button"
                    class="action"
                    disabled={changes.busy || !!blocked(selectedEntry, "unstaged")}
                    onclick={() => selectedEntry && void askResolve(selectedEntry)}>Mark as resolved…</button
                  >
                {:else}<button
                  type="button"
                  class="action"
                  disabled={changes.busy || !!(selectedEntry && blocked(selectedEntry, "unstaged"))}
                  title={changes.gitLocked ? LOCKED : undefined}
                  onclick={() => changes.selected && void changes.stage([changes.selected.path])}>Stage file</button
                >{/if}
                {#if selectedLeftOver && isRestorable(selectedLeftOver)}
                  <button
                    type="button"
                    class="action"
                    disabled={changes.busy || changes.gitLocked}
                    title={changes.gitLocked ? LOCKED : undefined}
                    onclick={() => changes.selected && void askDiscard([changes.selected.path], true)}>Restore…</button
                  >
                {:else}
                  <button
                    type="button"
                    class="action danger"
                    disabled={changes.busy || noDiscard !== null}
                    title={noDiscard ?? undefined}
                    onclick={() => changes.selected && void askDiscard([changes.selected.path])}>Discard…</button
                  >
                {/if}
              {/if}
            {/snippet}
            {#snippet notice()}
              {#if selectedLeftOver}
                <p class="left-over-note">
                  Left over from a {changes.view?.unfinished?.operation} that did not finish. {leftOverStep(
                    selectedLeftOver,
                    changes.selected?.side === "staged",
                  )}
                </p>
              {/if}
              {#if selectedEntry && owner}
                <div class="lock-card">
                  <div class="lock-tile" aria-hidden="true"><Icon name="lock" size={20} /></div>
                  <div class="lock-text">
                    <span class="lock-title">
                      <bdi>{splitPath(selectedEntry.path).name}</bdi> is locked by {owner.name}
                    </span>
                    <span class="lock-body">
                      You edited a read-only copy. It can't be committed until {ownerFirst} unlocks it — binary files
                      can't be merged.
                    </span>
                  </div>
                  <button type="button" class="action" disabled title="Available with the lock service"
                    >Ask {ownerFirst} to unlock</button
                  >
                </div>
              {/if}
            {/snippet}
          </DiffView>
        {:else if changes.view && changes.total === 0}
          <EmptyState icon="file" title="Working tree clean" body="Nothing to commit." />
        {:else if changes.view}
          <EmptyState icon="file" title="No file selected" body="Select a file to see its changes." />
        {/if}
      </section>
    </div>
  </div>

  <dialog
    bind:this={dialog}
    class="confirm"
    aria-labelledby="discard-title"
    onclose={() => (discardTargets = [])}
  >
    <h2 id="discard-title">
      {restoring ? "Restore" : "Discard changes to"}
      {discardTargets.length}
      {restoring ? "left-over " : ""}{discardTargets.length === 1 ? "file" : "files"}?
    </h2>
    {#if restoring}
      <p>
        {#if discardTargets.length === 1}
          It holds a version that git has, not your edits, and gets the version of the checked-out branch. If it changed
          in the meantime, it is kept.
        {:else}
          They hold a version that git has, not your edits, and get the version of the checked-out branch. Files that
          changed in the meantime are kept.
        {/if}
      </p>
    {:else}
      {#if discardTargets.some((p) => changes.leftOver.get(p)?.state === "unknown")}
        <p class="look">
          {discardTargets.length === 1
            ? "This file may hold somebody's own work. Look at it before you discard it."
            : "Some of these files may hold somebody's own work. Look at each before you discard them."}
        </p>
      {/if}
      <p>Your edits are replaced by {discardBrings}. Undo brings them back.</p>
    {/if}
    <ul>
      {#each discardTargets.slice(0, 10) as p (p)}
        <li><bdi class="mono" dir="ltr">{p}</bdi></li>
      {/each}
      {#if discardTargets.length > 10}
        <li class="more">and {discardTargets.length - 10} more</li>
      {/if}
    </ul>
    <div class="dialog-actions">
      <button type="button" class="action" bind:this={cancelButton} onclick={closeDialog}>Cancel</button>
      <button type="button" class="action danger-solid" onclick={() => void confirmDiscard()}>
        {restoring ? "Restore" : "Discard"} {discardTargets.length === 1 ? "file" : `${discardTargets.length} files`}
      </button>
    </div>
  </dialog>

  <dialog bind:this={linesDialog} class="confirm" aria-labelledby="lines-title" onclose={() => (linesToDiscard = null)}>
    <h2 id="lines-title">Discard {linesToDiscard?.what === "block" ? "this block" : linesToDiscard?.what}?</h2>
    <p>These lines go back to what Git has, only in the folder. Undo brings your edits back.</p>
    <ul><li><bdi class="mono" dir="ltr">{linesToDiscard?.path}</bdi></li></ul>
    <div class="dialog-actions">
      <button type="button" class="action" bind:this={keepLines} onclick={() => hide(linesDialog)}>Cancel</button>
      <button type="button" class="action danger-solid" onclick={discardLines}>Discard {linesToDiscard?.what}</button>
    </div>
  </dialog>

  <dialog bind:this={resolveDialog} class="confirm" aria-labelledby="resolve-title" onclose={() => (resolving = null)}>
    <h2 id="resolve-title">Mark <bdi>{splitPath(resolving?.path ?? "").name}</bdi> as resolved?</h2>
    {#if resolving && resolving.worktreeStamp === null}
      <p class="look">It is not in the folder: marking it as resolved deletes it.</p>
    {:else if isAsset(resolving?.path)}
      <p>The version now in the folder is the one that will be kept. Open it in Unreal Editor first if you are not sure.</p>
    {:else}
      <p>
        The file is kept exactly as it is in the folder now. If lines with <code>&lt;&lt;&lt;&lt;&lt;&lt;&lt;</code> or
        <code>&gt;&gt;&gt;&gt;&gt;&gt;&gt;</code> are still in it, they would be committed too: remove them first.
      </p>
    {/if}
    <div class="dialog-actions">
      <button type="button" class="action" bind:this={resolveCancel} onclick={() => hide(resolveDialog)}>Cancel</button>
      <button type="button" class="action" onclick={() => void confirmResolve()}>Mark as resolved</button>
    </div>
  </dialog>

  <dialog bind:this={commitDialog} class="confirm" aria-labelledby="left-over-title" onclose={() => answer(false)}>
    <h2 id="left-over-title">
      Commit {commitLeftOver.length} left-over {commitLeftOver.length === 1 ? "file" : "files"}?
    </h2>
    <p class="look">
      A switch or pull that did not finish left {commitLeftOver.length === 1 ? "this file" : "these files"}. Committing
      would undo or repeat somebody's work. Unstage and put in order what is not yours.
    </p>
    <ul>
      {#each commitLeftOver.slice(0, 10) as f (f.path)}
        <li><bdi class="mono" dir="ltr">{f.path}</bdi></li>
      {/each}
      {#if commitLeftOver.length > 10}
        <li class="more">and {commitLeftOver.length - 10} more</li>
      {/if}
    </ul>
    <div class="dialog-actions">
      <button type="button" class="action" bind:this={commitCancel} onclick={() => answer(false)}>Go back</button>
      <button type="button" class="action danger" onclick={() => answer(true)}>Commit anyway</button>
    </div>
  </dialog>
{/if}

<style>
  .several {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    height: 100%;
    padding: 16px;
    text-align: center;
  }
  .several h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
    color: var(--fg-0);
  }
  .several p {
    margin: 0 0 10px;
    color: var(--fg-2);
  }
  .several div {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
  }

  .recent-list {
    margin-top: 20px;
    width: min(420px, 100%);
    text-align: left;
  }
  .recent-label {
    margin: 0 8px 6px;
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
  }
  .recent-list ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .recent {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 44px;
    padding: 6px 8px;
    border: 0;
    border-radius: var(--r-sm);
    background: transparent;
    text-align: left;
  }
  .recent:hover:not(:disabled) {
    background: var(--hover-soft);
  }
  .recent-tile {
    width: 28px;
    height: 28px;
    flex: none;
    border-radius: var(--r-sm);
    background: var(--bg-3);
    color: var(--fg-1);
    font-weight: 700;
    display: grid;
    place-items: center;
  }
  .recent-text {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .recent-name {
    font-weight: 600;
    color: var(--fg-0);
  }
  .recent-path {
    font-size: var(--fs-xs);
    color: var(--fg-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .screen {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
  }
  .failed {
    flex: 1;
    min-height: 0;
  }
  .grow {
    flex: 1;
  }
  .ignored {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 44px;
    padding: 0 12px;
    color: var(--fg-1);
  }
  .ignored .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .ignored bdi,
  .ignored small {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ignored small {
    font-size: var(--fs-xs);
  }
  .filter {
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--bg-2);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 7px 10px;
    width: 240px;
    min-width: 110px;
    color: var(--fg-2);
  }
  .filter:focus-within {
    outline: 2px solid var(--volt-text);
    outline-offset: 2px;
  }
  .filter input {
    flex: 1;
    min-width: 0;
    background: transparent;
    border: 0;
    outline: none;
    color: var(--fg-0);
    padding: 0;
  }
  .filter .clear {
    display: grid;
    place-items: center;
    flex: none;
    width: 24px;
    height: 24px;
    margin: -4px -6px -4px 0;
    padding: 0;
    border: 0;
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--fg-2);
  }
  .filter .clear:hover {
    background: var(--hover-soft);
    color: var(--fg-0);
  }
  .filter input::placeholder {
    color: var(--fg-2);
  }
  kbd {
    font-family: var(--font-ui);
    font-size: var(--fs-xs);
    color: var(--fg-2);
  }
  .panes {
    flex: 1;
    display: flex;
    min-height: 0;
  }
  .list-pane {
    width: clamp(300px, 38vw, 440px);
    max-width: 60%;
    flex: none;
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--line);
    background: var(--bg-0);
    min-height: 0;
  }
  /* A long notice scrolls, so that files and the commit button stay in view. */
  .notices {
    flex: 0 1 auto;
    min-height: 0;
    max-height: 45%;
    overflow-y: auto;
  }
  .list {
    flex: 1 0 0;
    min-height: 100px;
    padding-top: 4px;
  }
  .clean {
    flex: 1;
    min-height: 0;
  }
  .loading {
    flex: 1;
    min-height: 0;
    padding: 4px 8px 0;
  }
  .loading-label {
    height: 46px;
    display: flex;
    align-items: flex-end;
    padding: 0 8px 8px;
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
  }
  .skeleton {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 44px;
    margin-bottom: 2px;
    padding: 0 8px;
    opacity: 0.7;
  }
  .sk-box,
  .sk-letter,
  .sk-line {
    background: var(--bg-3);
    border-radius: 4px;
  }
  .sk-box {
    width: 13px;
    height: 13px;
    flex: none;
  }
  .sk-letter {
    width: 10px;
    height: 12px;
    flex: none;
    margin-right: 8px;
  }
  .sk-text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .sk-line {
    height: 10px;
  }
  .sk-line.short {
    height: 8px;
  }
  @media (prefers-reduced-motion: no-preference) {
    .skeleton {
      animation: pulse 1.4s ease-in-out infinite;
    }
  }
  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }
  .section {
    height: 100%;
    display: flex;
    align-items: flex-end;
    gap: 8px;
    padding: 0 16px 8px;
  }
  .section-label {
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
  }
  .link {
    background: transparent;
    border: 0;
    color: var(--fg-2);
    font-size: var(--fs-sm);
    padding: 2px 4px;
    border-radius: var(--r-xs);
  }
  .link:hover:not(:disabled) {
    color: var(--fg-0);
  }
  .group-by {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    padding: 12px 16px 0;
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .group-by input {
    margin: 0;
    accent-color: var(--volt);
  }
  .folder {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 100%;
    padding: 0 12px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  .folder.in-level {
    padding-inline-start: 48px;
  }
  .fold {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 8px;
    min-width: 0;
    height: 32px;
    padding: 0;
    border: 0;
    border-radius: var(--r-xs);
    background: none;
    color: inherit;
    font: inherit;
    text-align: start;
  }
  .fold bdi {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .arrow {
    flex: none;
    width: 12px;
  }
  .count {
    color: var(--fg-2);
    font-weight: 400;
  }
  .folder .link {
    font-weight: 400;
  }
  .row-wrap {
    padding: 1px 8px;
  }
  .commit-status {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .commit-status :global(svg) {
    color: var(--info);
    flex: none;
  }
  .conflicts {
    color: var(--warn-text);
  }
  .commit-status.no-branch {
    align-items: flex-start;
    color: var(--fg-1);
  }
  .commit-status.no-branch :global(svg) {
    color: var(--warn);
    margin-top: 2px;
  }
  .inline-link {
    background: transparent;
    border: 0;
    padding: 0;
    color: var(--fg-0);
    text-decoration: underline;
  }
  .diff-pane {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-0);
  }
  .action {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
    white-space: nowrap;
    flex: none;
  }
  .action:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .action:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
  .danger {
    background: transparent;
    border-color: color-mix(in srgb, var(--err) 40%, transparent);
    color: var(--err);
  }
  .danger:disabled,
  .link:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  .danger-solid {
    background: var(--err);
    border-color: transparent;
    color: var(--bg-2);
    font-weight: 700;
  }
  .danger-solid:hover:not(:disabled) {
    background: var(--err);
    border-color: transparent;
    filter: brightness(1.1);
  }
  .left-over-note {
    margin: 0;
    padding: 10px 12px;
    border-radius: var(--r-md);
    background: var(--warn-soft);
    color: var(--fg-0);
    font-size: var(--fs-sm);
    line-height: 1.5;
  }
  .last-commit {
    color: var(--fg-2);
    font-size: var(--fs-sm);
    line-height: 1.4;
    overflow-wrap: anywhere;
  }
  .conflict-card {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    margin: 20px;
    padding: 16px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    background: var(--bg-1);
  }
  .conflict-card :global(svg) {
    flex: none;
    color: var(--warn);
  }
  .conflict-text {
    display: flex;
    flex-direction: column;
    gap: 4px;
    line-height: 1.5;
  }
  .conflict-text span {
    color: var(--fg-1);
  }
  .lock-card {
    padding: 16px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    background: var(--bg-1);
    display: flex;
    gap: 16px;
    align-items: center;
  }
  .lock-tile {
    width: 44px;
    height: 44px;
    border-radius: var(--r-sm);
    background: var(--lock-theirs-soft);
    color: var(--lock-theirs-text);
    display: grid;
    place-items: center;
    flex: none;
  }
  .lock-text {
    display: flex;
    flex-direction: column;
    gap: 4px;
    flex: 1;
    min-width: 0;
  }
  .lock-title {
    font-weight: 600;
  }
  .lock-body {
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .confirm {
    width: min(480px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .confirm::backdrop {
    background: var(--overlay);
  }
  .confirm h2 {
    margin: 0 0 8px;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
  }
  .confirm p {
    margin: 0 0 12px;
    color: var(--fg-2);
  }
  .confirm .look {
    color: var(--fg-0);
  }
  .confirm ul {
    margin: 0 0 16px;
    padding: 10px 12px;
    list-style: none;
    background: var(--bg-0);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    max-height: 220px;
    overflow: auto;
    font-size: var(--fs-sm);
  }
  .confirm li {
    padding: 2px 0;
    overflow-wrap: anywhere;
  }
  .more {
    color: var(--fg-2);
  }
  .dialog-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
