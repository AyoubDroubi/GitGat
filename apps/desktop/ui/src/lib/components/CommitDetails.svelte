<script lang="ts">
  import { tick } from "svelte";
  import { copyKey, copyPath, copyText, pathItems } from "../copy";
  import { exactTime, splitPath } from "../format";
  import { menuOn } from "../menu";
  import { explorerItem } from "../outside";
  import { historyItem } from "../stores/finder.svelte";
  import type { CommitFile, CommitFiles, HistoryRow } from "../types";
  import Icon from "./Icon.svelte";
  import RefChip from "./RefChip.svelte";
  import VirtualList from "./VirtualList.svelte";

  let {
    row,
    description = "",
    descriptionFailed = false,
    files = null,
    filesLoading = false,
    filesError = null,
    selectedFile = null,
    looking = null,
    onparent,
    onstoplooking,
    onfile,
    onopen,
  }: {
    row: HistoryRow;
    /** The message after its first line. */
    description?: string;
    descriptionFailed?: boolean;
    /** Files of `row` (null while loading). */
    files?: CommitFiles | null;
    filesLoading?: boolean;
    filesError?: string | null;
    /** Path whose diff is open. */
    selectedFile?: string | null;
    /** Id of the parent whose page is being looked for. */
    looking?: string | null;
    /** Goes to a parent commit, also one that is not loaded yet. */
    onparent?: (id: string) => void;
    onstoplooking?: () => void;
    /** Opens the diff of a file. */
    onfile?: (path: string) => void;
    /** Enter: the file is chosen, and the keyboard goes into its changes. */
    onopen?: (path: string) => void;
  } = $props();

  /** File rows in the details pane (compact, as in the artboard). */
  const FILE_ROW = 32;
  const STATUS_NAME: Record<CommitFile["status"], string> = {
    A: "added",
    M: "modified",
    D: "deleted",
    R: "renamed",
    C: "copied",
    T: "type changed",
  };

  let fileList: { scrollToIndex(i: number): void } | undefined = $state();
  let fileListEl: HTMLDivElement | undefined = $state();
  /** Rows on screen, for the page keys. */
  let inView = 1;

  const fileCount = $derived(
    files ? `${files.files.length.toLocaleString("en-US")}${files.truncated ? "+" : ""}` : null,
  );

  $effect(() => {
    if (!fileListEl) return;
    return menuOn(fileListEl, "[data-file]", (row) => {
      const path = files?.files[Number(row.dataset.file)]?.path;
      // Not Open: that would show the file of today, not of this commit.
      return path ? { items: [historyItem(path), explorerItem(path), "line", ...pathItems(path)] } : null;
    });
  });

  async function onFileKeydown(e: KeyboardEvent) {
    if (!files || !(e.target instanceof HTMLElement) || !e.target.matches("[data-file]")) return;
    const at = Number(e.target.dataset.file);
    const copy = copyKey(e);
    if (copy) {
      e.preventDefault();
      copyPath(files.files[at].path, copy === "full");
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      onopen?.(files.files[at].path);
      return;
    }
    const last = files.files.length - 1;
    const page = Math.max(1, inView - 1);
    const target: Record<string, number> = {
      ArrowDown: at + 1,
      ArrowUp: at - 1,
      PageDown: at + page,
      PageUp: at - page,
      Home: 0,
      End: last,
    };
    if (!(e.key in target) || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    const next = Math.max(0, Math.min(last, target[e.key]));
    fileList?.scrollToIndex(next);
    await tick();
    fileListEl?.querySelector<HTMLElement>(`[data-file="${next}"]`)?.focus();
  }

  let title: HTMLHeadingElement | undefined = $state();
  let copied = $state(false);

  /** Lines of a description before it is cut (`-webkit-line-clamp` below). */
  const CUT_LINES = 9;
  let textEl: HTMLParagraphElement | undefined = $state();
  let expanded = $state(false);
  /** Long lines wrap, so only the drawn text knows whether some of it is hidden. */
  let overflows = $state(false);
  const isLong = $derived(overflows || description.split("\n").length > CUT_LINES);

  $effect(() => {
    void description;
    expanded = false;
    overflows = false;
    void tick().then(() => (overflows = !!textEl && textEl.scrollHeight > textEl.clientHeight + 1));
  });

  const initials = $derived(
    row.authorName
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((w) => w[0]?.toUpperCase() ?? "")
      .join("") || "?",
  );
  const when = $derived(exactTime(row.time));

  /** Moves keyboard focus into the pane (Enter on a history row). */
  export function focus(): void {
    title?.focus();
  }

  /** Moves the focus to the row of a file, when it is listed. */
  export async function focusFile(path: string): Promise<void> {
    const at = files?.files.findIndex((f) => f.path === path) ?? -1;
    if (at < 0) return focus();
    fileList?.scrollToIndex(at);
    await tick();
    fileListEl?.querySelector<HTMLElement>(`[data-file="${at}"]`)?.focus();
  }

  async function copy() {
    if (!(await copyText(row.id, "Commit ID copied"))) return;
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }
</script>

<div class="head">
  <span class="label">{row.parents.length > 1 ? "Merge commit" : "Commit"}</span>
  <h2 id="commit-details-title" tabindex="-1" dir="auto" bind:this={title}>{row.summary}</h2>
  {#if description}
    <p class={["commit-text", !expanded && "cut"]} dir="auto" bind:this={textEl}>{description}</p>
    {#if isLong}
      <button type="button" class="commit-more" aria-expanded={expanded} onclick={() => (expanded = !expanded)}>
        {expanded ? "Show less" : "Show all"}
      </button>
    {/if}
  {:else if descriptionFailed}
    <span class="muted">The description could not be read.</span>
  {/if}
  <div class="author">
    <span class="avatar" aria-hidden="true">{initials}</span>
    <span class="who">
      <bdi class="name">{row.authorName}</bdi>
      <span class="when">{when}</span>
    </span>
  </div>
  <div class="hash">
    <code class="full">{row.id}</code>
    <button type="button" class="icon-btn" aria-label="Copy full commit hash" title="Copy" onclick={() => void copy()}>
      <Icon name={copied ? "check" : "copy"} size={14} />
    </button>
  </div>
  <div class="parents">
    <span class="muted">{row.parents.length === 0 ? "Root commit · no parents" : row.parents.length === 1 ? "Parent" : "Parents"}</span>
    {#each row.parents as p (p)}
      <button
        type="button"
        class="parent mono"
        title="Show {p.slice(0, 7)}"
        onclick={() => onparent?.(p)}>{p.slice(0, 7)}</button
      >
    {/each}
    {#if looking}
      <span class="muted" role="status">Looking for {looking.slice(0, 7)}…</span>
      <button type="button" class="parent" onclick={() => onstoplooking?.()}>Cancel</button>
    {/if}
  </div>
  {#if row.refs.length > 0}
    <div class="refs">
      {#each row.refs as r (r.kind + r.name)}<RefChip label={r} />{/each}
    </div>
  {/if}
</div>

<div class="files">
  <span class="label files-label">{fileCount === null ? "Files" : `Files · ${fileCount}`}</span>
  {#if filesError}
    <p class="note" role="alert">{filesError}</p>
  {:else if !files}
    <p class="note" aria-busy={filesLoading ? "true" : undefined}>Reading files…</p>
  {:else if files.files.length === 0}
    <p class="note">No file changes (an empty commit, or a merge that took the first parent as is).</p>
  {:else}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="file-list" bind:this={fileListEl} onkeydown={(e) => void onFileKeydown(e)}>
      <VirtualList bind:this={fileList} items={files.files} rowHeight={FILE_ROW} overscan={10} label="Changed files" onrange={(first, last) => (inView = last - first)}>
        {#snippet row(f: CommitFile, i: number)}
          <button
            type="button"
            class={["file", selectedFile === f.path && "selected"]}
            data-file={i}
            aria-current={selectedFile === f.path ? "true" : undefined}
            title={f.renamedFrom ? `${f.renamedFrom} → ${f.path}` : f.path}
            onclick={() => onfile?.(f.path)}
          >
            <span class={["letter", `s-${f.status}`]} aria-hidden="true">{f.status}</span>
            <span class="sr-only">{STATUS_NAME[f.status]}:</span>
            <bdi class="file-path" dir="ltr"><span class="folder">{splitPath(f.path).folder}</span>{splitPath(f.path).name}</bdi>
          </button>
        {/snippet}
      </VirtualList>
    </div>
    {#if files.truncated}
      <p class="note">Only the first 2,000 files are listed.</p>
    {/if}
  {/if}
</div>

<style>
  .head {
    flex: none;
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    border-bottom: 1px solid var(--line);
  }
  .label {
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
  }
  h2 {
    margin: 0;
    font-size: var(--fs-lg);
    font-weight: 600;
    line-height: 1.4;
    overflow-wrap: anywhere;
  }
  .commit-text {
    margin: 0;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .commit-text.cut {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 9;
    line-clamp: 9;
    overflow: hidden;
  }
  .commit-more {
    align-self: flex-start;
    margin-top: -4px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--volt-text);
    font: inherit;
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  .author {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .avatar {
    width: 28px;
    height: 28px;
    border-radius: 50%;
    background: var(--bg-3);
    color: var(--fg-1);
    display: grid;
    place-items: center;
    font-size: var(--fs-xs);
    font-weight: 700;
    flex: none;
  }
  .who {
    display: flex;
    flex-direction: column;
  }
  .name {
    font-weight: 500;
  }
  .when,
  .muted {
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .hash {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .full {
    font-size: var(--fs-sm);
    color: var(--fg-1);
    overflow-wrap: anywhere;
    min-width: 0;
  }
  .icon-btn {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-1);
  }
  .icon-btn:hover {
    color: var(--fg-0);
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .parents,
  .refs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .parent {
    background: transparent;
    border: 1px solid var(--line-2);
    border-radius: var(--r-xs);
    padding: 1px 6px;
    font-size: var(--fs-sm);
    color: var(--fg-1);
  }
  .parent:hover {
    color: var(--fg-0);
    border-color: var(--line-2);
  }
  .files {
    padding: 14px 12px 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex: 1;
    /* Keeps room for the list when a long message fills the column. */
    min-height: 180px;
  }
  .files-label {
    padding: 0 8px;
  }
  .file-list {
    flex: 1;
    min-height: 120px;
  }
  .file {
    width: 100%;
    height: 30px;
    margin: 1px 0;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 8px;
    background: transparent;
    border: 0;
    border-radius: var(--r-xs);
    color: var(--fg-0);
    font-size: 12.5px;
    text-align: left;
  }
  .file:hover {
    background: var(--hover-soft);
  }
  .file.selected {
    background: var(--volt-soft);
  }
  .letter {
    width: 16px;
    flex: none;
    font-family: var(--font-mono);
    color: var(--status-modified);
  }
  .s-A {
    color: var(--status-added);
  }
  .s-D {
    color: var(--status-deleted);
  }
  .s-R,
  .s-C {
    color: var(--status-renamed);
  }
  .file-path {
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .folder {
    color: var(--fg-2);
  }
  .file.selected .folder {
    color: var(--fg-1);
  }
  .note {
    padding: 0 8px;
    margin: 0;
    color: var(--fg-2);
    font-size: var(--fs-sm);
    line-height: 1.5;
  }
</style>
