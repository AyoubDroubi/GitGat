<script module lang="ts">
  import type { DiffLine, Hunk } from "../types";

  export type DiffMode = "unified" | "split";

  export type UnifiedRow = { t: "hunk"; header: string } | { t: "line"; line: DiffLine };
  export type SplitRow =
    | { t: "hunk"; header: string }
    | { t: "pair"; left: DiffLine | null; right: DiffLine | null; changed: boolean }
    | { t: "note"; line: DiffLine };

  export function unifiedRows(hunks: Hunk[]): UnifiedRow[] {
    const out: UnifiedRow[] = [];
    for (const h of hunks) {
      out.push({ t: "hunk", header: h.header });
      for (const line of h.lines) out.push({ t: "line", line });
    }
    return out;
  }

  /** Context lines side by side; a deleted run pairs with the added run after it. */
  export function splitRows(hunks: Hunk[]): SplitRow[] {
    const out: SplitRow[] = [];
    for (const h of hunks) {
      out.push({ t: "hunk", header: h.header });
      let deleted: DiffLine[] = [];
      let added: DiffLine[] = [];
      const flush = () => {
        const n = Math.max(deleted.length, added.length);
        for (let i = 0; i < n; i++) {
          out.push({ t: "pair", left: deleted[i] ?? null, right: added[i] ?? null, changed: true });
        }
        deleted = [];
        added = [];
      };
      for (const line of h.lines) {
        if (line.kind === "deleted") {
          if (added.length) flush();
          deleted.push(line);
        } else if (line.kind === "added") {
          added.push(line);
        } else if (line.kind === "context") {
          flush();
          out.push({ t: "pair", left: line, right: line, changed: false });
        } else {
          flush();
          out.push({ t: "note", line });
        }
      }
      flush();
    }
    return out;
  }
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import { formatBytes, splitPath } from "../format";
  import type { FileDiff } from "../types";
  import Icon from "./Icon.svelte";
  import VirtualList from "./VirtualList.svelte";

  let {
    diff,
    path = null,
    loading = false,
    fullLoading = false,
    mode = $bindable("unified"),
    onshowfull,
    failed = false,
    onretry,
    actions,
    notice,
    instead,
  }: {
    diff: FileDiff | null;
    /** Header path while no diff is loaded yet. */
    path?: string | null;
    loading?: boolean;
    fullLoading?: boolean;
    mode?: DiffMode;
    onshowfull?: () => void;
    /** Nothing is shown because the diff could not be read. */
    failed?: boolean;
    onretry?: () => void;
    /** Buttons at the right of the header (Stage file, Discard). */
    actions?: Snippet;
    /** Card shown above the diff (e.g. a teammate's lock). */
    notice?: Snippet;
    /** Shown where the diff would be, for a file that has none. */
    instead?: Snippet;
  } = $props();

  const ROW = 22;

  const shownPath = $derived(diff?.path ?? path);
  const parts = $derived(shownPath ? splitPath(shownPath) : null);
  const text = $derived(diff?.kind.type === "text" ? diff.kind : null);
  const binary = $derived(diff?.kind.type === "binary" ? diff.kind : null);
  const unified = $derived(text ? unifiedRows(text.hunks) : []);
  const split = $derived(text && mode === "split" ? splitRows(text.hunks) : []);

  let list: { focus(): void } | undefined = $state();
  let body: HTMLDivElement | undefined = $state();

  /**
   * Moves keyboard focus into the diff (Enter in the file list): the line
   * list when there is one, else the binary card / message, else the body.
   */
  export function focusBody(): void {
    if (list) {
      list.focus();
      return;
    }
    const target = body?.querySelector<HTMLElement>("[data-focus-target]");
    (target ?? body)?.focus();
  }

  const marker = (kind: DiffLine["kind"]) =>
    kind === "added" ? "+" : kind === "deleted" ? "−" : kind === "noNewline" ? "" : " ";
</script>

<header class="bar">
  {#if parts}
    <bdi class="path" dir="ltr" title={shownPath}><span class="folder">{parts.folder}</span><span class="name">{parts.name}</span></bdi>
  {:else}
    <div class="grow"></div>
  {/if}
  {#if text}
    <div class="toggle" role="group" aria-label="Diff layout">
      <button type="button" aria-pressed={mode === "unified"} onclick={() => (mode = "unified")}
        >Unified</button
      >
      <button type="button" aria-pressed={mode === "split"} onclick={() => (mode = "split")}>Split</button>
    </div>
  {/if}
  {@render actions?.()}
</header>

<div class="body" bind:this={body} tabindex="-1" aria-busy={loading}>
  {#if notice}
    <div class="notice-slot">{@render notice()}</div>
  {/if}

  {#if instead}
    {@render instead()}
  {:else if !diff && failed && !loading}
    <div class="truncated" role="status">
      <span>The changes of this file could not be read.</span>
      <button type="button" onclick={() => onretry?.()}>Try again</button>
    </div>
  {:else if !diff}
    <p class="placeholder">{loading ? "Reading the diff…" : "Select a file to see its changes."}</p>
  {:else if binary}
    <div class="binary-card" tabindex="-1" data-focus-target>
      <div class="tile" aria-hidden="true">
        <Icon name="file" size={20} />
      </div>
      <div class="binary-text">
        <div class="binary-title">
          <span>Binary file</span>
          {#if binary.isLfs}<span class="tag">Git LFS</span>{/if}
        </div>
        <div class="sizes">
          {#if binary.oldSize === null && binary.newSize !== null}
            New file · {formatBytes(binary.newSize)}
          {:else if binary.newSize === null && binary.oldSize !== null}
            Deleted · was {formatBytes(binary.oldSize)}
          {:else if binary.oldSize !== null && binary.newSize !== null}
            {formatBytes(binary.oldSize)} → {formatBytes(binary.newSize)}
          {:else}
            Size unknown
          {/if}
        </div>
        <div class="hint">Binary content can't be shown or merged line by line.</div>
      </div>
    </div>
  {:else if text}
    {#if text.truncated}
      <div class="truncated" role="status">
        <span>Large diff: only the first 5,000 lines are shown.</span>
        <button type="button" onclick={() => onshowfull?.()} disabled={fullLoading}>
          {fullLoading ? "Reading…" : "Show full diff"}
        </button>
      </div>
    {/if}
    {#if text.hunks.length === 0}
      <p class="placeholder" tabindex="-1" data-focus-target>No line changes (mode, rename or empty file).</p>
    {:else}
      <div class="lines">
        {#if mode === "unified"}
          <VirtualList
            bind:this={list}
            items={unified}
            rowHeight={ROW}
            overscan={20}
            horizontal
            tabindex={0}
            label="Diff lines"
          >
            {#snippet row(r: UnifiedRow)}
              {#if r.t === "hunk"}
                <div class="hunk">{r.header}</div>
              {:else}
                <div class={["line", r.line.kind]}>
                  <span class="num old">{r.line.oldNo ?? ""}</span>
                  <span class="num new">{r.line.newNo ?? ""}</span>
                  <span class="mark" aria-hidden="true">{marker(r.line.kind)}</span>
                  <span class="code">{r.line.text}</span>
                </div>
              {/if}
            {/snippet}
          </VirtualList>
        {:else}
          <VirtualList
            bind:this={list}
            items={split}
            rowHeight={ROW}
            overscan={20}
            tabindex={0}
            label="Diff lines, side by side"
          >
            {#snippet row(r: SplitRow)}
              {#if r.t === "hunk"}
                <div class="hunk">{r.header}</div>
              {:else if r.t === "note"}
                <div class="line noNewline"><span class="code">{r.line.text}</span></div>
              {:else}
                <div class={["pair", r.changed && "changed"]}>
                  <div class={["half", "left", r.left?.kind ?? "empty"]}>
                    <span class="num old">{r.left?.oldNo ?? ""}</span>
                    <span class="mark" aria-hidden="true">{r.left ? marker(r.left.kind) : ""}</span>
                    <span class="code">{r.left?.text ?? ""}</span>
                  </div>
                  <div class={["half", "right", r.right?.kind ?? "empty"]}>
                    <span class="num new">{r.right?.newNo ?? ""}</span>
                    <span class="mark" aria-hidden="true">{r.right ? marker(r.right.kind) : ""}</span>
                    <span class="code">{r.right?.text ?? ""}</span>
                  </div>
                </div>
              {/if}
            {/snippet}
          </VirtualList>
        {/if}
      </div>
    {/if}
  {/if}
</div>

<style>
  .bar {
    min-height: 48px;
    flex: none;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 10px;
    padding: 6px 20px;
    border-bottom: 1px solid var(--line);
  }
  .path {
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    color: var(--fg-1);
    white-space: nowrap;
    display: flex;
    flex: 1 1 180px;
    min-width: 0;
  }
  .path .folder,
  .path .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* The folder gives way first. */
  .path .folder {
    flex: 0 1000 auto;
    min-width: 0;
  }
  .path .name {
    color: var(--fg-0);
    font-weight: 500;
  }
  .grow {
    flex: 1;
  }
  .toggle {
    display: flex;
    flex: none;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 2px;
  }
  .toggle button {
    background: transparent;
    border: 0;
    border-radius: var(--r-xs);
    padding: 5px 10px;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .toggle button[aria-pressed="true"] {
    background: var(--bg-4);
    color: var(--fg-0);
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding: 12px 0 0;
  }
  .body:focus-visible,
  [data-focus-target]:focus-visible,
  [data-focus-target]:focus {
    outline: 2px solid var(--volt-text);
    outline-offset: -2px;
  }
  .notice-slot {
    padding: 0 20px 12px;
    flex: none;
  }
  .placeholder {
    margin: 0;
    padding: 8px 20px;
    color: var(--fg-2);
  }
  .lines {
    flex: 1;
    min-height: 0;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 22px;
  }
  .hunk {
    color: var(--fg-2);
    padding: 0 20px;
    white-space: pre;
  }
  .line {
    display: flex;
    padding: 0 20px;
    white-space: pre;
    color: var(--fg-1);
  }
  .num {
    width: 40px;
    flex: none;
    color: var(--fg-2);
    user-select: none;
  }
  .mark {
    width: 16px;
    flex: none;
    user-select: none;
  }
  .line.added,
  .half.added {
    background: var(--diff-added-soft);
    color: var(--diff-added-text);
  }
  .line.deleted,
  .half.deleted {
    background: var(--diff-deleted-soft);
    color: var(--diff-deleted-text);
  }
  .line.added .num,
  .half.added .num,
  .line.deleted .num,
  .half.deleted .num {
    color: inherit;
  }
  .line.noNewline {
    color: var(--fg-2);
    font-style: italic;
  }
  .pair {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    height: 100%;
  }
  .half {
    display: flex;
    padding: 0 12px 0 20px;
    white-space: pre;
    overflow: hidden;
    color: var(--fg-1);
  }
  .half.right {
    border-left: 1px solid var(--line);
  }
  .half .code {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .binary-card,
  .truncated {
    margin: 0 20px 12px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    background: var(--bg-1);
  }
  .binary-card {
    padding: 16px;
    display: flex;
    gap: 16px;
    align-items: center;
  }
  .tile {
    width: 44px;
    height: 44px;
    flex: none;
    border-radius: var(--r-sm);
    background: var(--bg-3);
    color: var(--fg-1);
    display: grid;
    place-items: center;
  }
  .binary-text {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .binary-title {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
  }
  .tag {
    border-radius: var(--r-xs);
    padding: 2px 6px;
    font-size: var(--fs-xs);
    font-weight: 600;
    background: var(--info-soft);
    color: var(--fg-0);
  }
  .sizes {
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    color: var(--fg-1);
  }
  .hint {
    font-size: var(--fs-sm);
    color: var(--fg-2);
  }
  .truncated {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px 10px 16px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .truncated span {
    flex: 1;
  }
  .truncated button {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
</style>
