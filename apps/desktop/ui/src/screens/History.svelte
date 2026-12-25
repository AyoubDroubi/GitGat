<script lang="ts">
  import { tick, untrack } from "svelte";
  import CommitDetails from "../lib/components/CommitDetails.svelte";
  import DiffView from "../lib/components/DiffView.svelte";
  import type { DiffMode } from "../lib/components/DiffView.svelte";
  import EmptyState from "../lib/components/EmptyState.svelte";
  import NoRepository from "../lib/components/NoRepository.svelte";
  import GraphCanvas from "../lib/components/GraphCanvas.svelte";
  import RefChip from "../lib/components/RefChip.svelte";
  import TopBar from "../lib/components/TopBar.svelte";
  import VirtualList from "../lib/components/VirtualList.svelte";
  import { historyDate } from "../lib/format";
  import { laneX, ROW_HEIGHT } from "../lib/graph";
  import { history } from "../lib/stores/history.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import type { HistoryRow } from "../lib/types";

  /** Lanes beyond this many are clipped (the column would crowd the message). */
  const MAX_LANES = 9;
  /** Names up to this long ("main", "v0.3.0") are never cut: little would be left. */
  const SHORT_REF = 8;

  let listEl: HTMLDivElement | undefined = $state();
  let list: { scrollToIndex(i: number): void } | undefined = $state();
  let details: { focus(): void } | undefined = $state();
  let diffMode = $state<DiffMode>("unified");
  let visible = $state.raw({ first: 0, last: 1 });

  /** The one row that Tab reaches: the selected one, or the first in view. */
  const stop = $derived(
    history.selectedIndex >= visible.first && history.selectedIndex < visible.last
      ? history.selectedIndex
      : visible.first,
  );

  /** As wide as its lanes, and never narrower than its heading. */
  const graphWidth = $derived(
    Math.max(64, Math.min(laneX(MAX_LANES - 1) + 20, laneX(history.lanes - 1) + 20)),
  );
  const countLabel = $derived(
    history.loaded
      ? `All branches · ${history.rows.length.toLocaleString("en-US")}${history.hasMore ? "+" : ""} commits`
      : "All branches",
  );

  $effect(() => {
    void repo.opened;
    // Every visit shows the current history (a commit or switch may have
    // happened elsewhere); the selection is kept by commit id.
    untrack(() => {
      if (history.loaded) void history.refresh();
      else void history.load();
    });
  });

  async function focusRow(index: number) {
    if (index < 0) return;
    list?.scrollToIndex(index);
    await tick();
    listEl?.querySelector<HTMLElement>(`[data-index="${index}"]`)?.focus();
  }

  function onListKeydown(e: KeyboardEvent) {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    if (!(e.target instanceof HTMLElement) || !e.target.matches("[data-row-button]")) return;
    let next: number | null = null;
    if (e.key === "ArrowDown") next = history.move(1);
    else if (e.key === "ArrowUp") next = history.move(-1);
    else if (e.key === "Home") next = history.move(-history.rows.length);
    else if (e.key === "End") next = history.move(history.rows.length);
    else if (e.key === "Enter") {
      e.preventDefault();
      const at = Number(e.target.dataset.index);
      if (history.selectedIndex !== at) history.select(at);
      void tick().then(() => details?.focus());
      return;
    } else return;
    e.preventDefault();
    void focusRow(next);
  }

  function selectParent(id: string): boolean {
    const at = history.indexOf(id);
    if (at < 0) return false;
    history.select(at);
    void focusRow(at);
    return true;
  }

  const rowLabel = (r: HistoryRow) =>
    [r.summary, ...r.refs.map((x) => x.name), r.authorName, historyDate(r.time), r.shortId].join(", ");
</script>

{#if !repo.summary}
  <NoRepository icon="history" body="Open a local Git repository to see its history." />
{:else}
  <div class="screen">
    <TopBar title="History">
      <span class="count">{countLabel}</span>
    </TopBar>

    <div class="panes">
      <section class="commits" aria-label="Commits">
        <div class="columns" aria-hidden="true">
          <span style:width="{graphWidth}px">Graph</span><span>Message</span><span class="author-head">Author</span><span>Date</span><span class="hash">Commit</span>
        </div>

        {#if history.error && !history.loaded}
          <div class="fill" role="alert">
            <EmptyState
              icon="alert"
              title="Can't read the history"
              body={history.error}
              actionLabel="Try again"
              busy={history.loading}
              onaction={() => void history.load()}
            />
          </div>
        {:else if !history.loaded}
          <div class="fill loading" aria-busy="true" aria-live="polite">Loading history…</div>
        {:else if history.rows.length === 0}
          <div class="fill">
            <EmptyState icon="history" title="No commits yet" body="Commit your first change to start the history." />
          </div>
        {:else}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="list" bind:this={listEl} onkeydown={onListKeydown}>
            <VirtualList
              bind:this={list}
              items={history.rows}
              rowHeight={ROW_HEIGHT}
              overscan={10}
              label="Commit list"
              initialScrollTop={history.scrollTop}
              onscrolled={(top) => (history.scrollTop = top)}
              onrange={(first, last) => {
                visible = { first, last };
                void history.onRange(first, last);
              }}
            >
              {#snippet overlay(start: number, end: number)}
                <GraphCanvas
                  rows={history.rows}
                  edges={history.edges}
                  {start}
                  {end}
                  width={graphWidth}
                  maxLanes={MAX_LANES}
                />
              {/snippet}
              {#snippet row(r: HistoryRow, i: number)}
                <button
                  type="button"
                  class={["row", history.selectedIndex === i && "selected"]}
                  data-row-button
                  data-index={i}
                  tabindex={i === stop ? 0 : -1}
                  aria-current={history.selectedIndex === i ? "true" : undefined}
                  aria-label={rowLabel(r)}
                  onclick={() => history.select(i)}
                >
                  <span style:width="{graphWidth}px"></span>
                  <span class="message">
                    {#if r.refs.length > 0}
                      <span class="refs">
                        {#each r.refs as ref (ref.kind + ref.name)}
                          <span class={["ref", ref.name.length <= SHORT_REF && "whole"]}><RefChip label={ref} /></span>
                        {/each}
                      </span>
                    {/if}
                    <bdi class="summary" title={r.summary}>{r.summary}</bdi>
                  </span>
                  <bdi class="author">{r.authorName}</bdi>
                  <span class="date">{historyDate(r.time)}</span>
                  <span class="hash mono">{r.shortId}</span>
                </button>
              {/snippet}
            </VirtualList>
          </div>
          {#if history.loading}
            <div class="more" aria-live="polite">Loading more commits…</div>
          {/if}
        {/if}
        {#if history.selectedFile}
          <section class="diff-panel" aria-label="Diff of {history.selectedFile}">
            <DiffView
              bind:mode={diffMode}
              diff={history.fileDiff}
              path={history.selectedFile}
              loading={history.fileDiffLoading}
              fullLoading={history.fileDiffLoading && !history.fileDiffFull}
              onshowfull={() => void history.showFullFileDiff()}
            >
              {#snippet actions()}
                <button type="button" class="close" onclick={() => history.closeFile()}>Close</button>
              {/snippet}
            </DiffView>
          </section>
        {/if}
      </section>

      <aside class="details" aria-label="Commit details">
        {#if history.selected}
          <CommitDetails
            bind:this={details}
            row={history.selected}
            files={history.files}
            filesLoading={history.filesLoading}
            filesError={history.filesError}
            selectedFile={history.selectedFile}
            onparent={selectParent}
            onfile={(path) => void history.selectFile(path)}
          />
        {:else if history.loaded && history.rows.length > 0}
          <EmptyState icon="history" title="No commit selected" body="Select a commit to see its details." />
        {/if}
      </aside>
    </div>
  </div>
{/if}

<style>
  .screen {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
  }
  .count {
    color: var(--fg-2);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  .panes {
    flex: 1;
    display: flex;
    min-height: 0;
  }
  .commits {
    container-type: inline-size;
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--line);
    background: var(--bg-0);
  }
  /* The message takes all the room the others leave. */
  .columns,
  .row {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) 110px 84px 60px;
    column-gap: 12px;
  }
  /* A small window: the id is also in the details, the message is not worth cutting for it. */
  @container (max-width: 640px) {
    .columns,
    .row {
      grid-template-columns: auto minmax(0, 1fr) 90px 80px;
    }
    .hash {
      display: none;
    }
  }
  /* Large text: the details have the author too. */
  @container (max-width: 520px) {
    .columns,
    .row {
      grid-template-columns: auto minmax(0, 1fr) 80px;
    }
    .author,
    .author-head {
      display: none;
    }
  }
  .columns {
    padding: 10px 20px;
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .fill {
    flex: 1;
    min-height: 0;
  }
  .loading {
    display: grid;
    place-items: center;
    color: var(--fg-2);
  }
  .list {
    flex: 1;
    min-height: 0;
  }
  .row {
    align-items: center;
    width: 100%;
    height: 44px;
    padding: 0 20px;
    background: transparent;
    border: 0;
    border-radius: 0;
    color: var(--fg-0);
    text-align: left;
    position: relative;
  }
  .row:hover {
    background: var(--hover-soft);
  }
  .row.selected {
    background: var(--volt-soft);
  }
  .row.selected::before {
    content: "";
    position: absolute;
    inset: 0 auto 0 0;
    width: 2px;
    background: var(--grad-volt) border-box;
  }
  .row:focus-visible {
    outline-offset: -2px;
  }
  .message {
    display: flex;
    gap: 8px;
    align-items: center;
    min-width: 0;
  }
  /* Branch names give way before they push the message out. */
  .refs {
    display: flex;
    gap: 4px;
    flex: 0 1 auto;
    min-width: 0;
    max-width: 45%;
    overflow: hidden;
  }
  .ref {
    display: flex;
    flex: 0 1 auto;
    min-width: 32px;
  }
  .ref.whole {
    flex-shrink: 0;
  }
  .ref :global(.chip) {
    flex: 0 1 auto;
    min-width: 0;
  }
  .summary {
    flex: 1;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }
  .selected .summary {
    font-weight: 500;
  }
  .author {
    color: var(--fg-1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .date,
  .row .hash {
    color: var(--fg-2);
    white-space: nowrap;
  }
  .more {
    flex: none;
    padding: 6px 20px;
    font-size: var(--fs-sm);
    color: var(--fg-2);
    border-top: 1px solid var(--line);
  }
  .details {
    width: clamp(240px, 25vw, 400px);
    flex: none;
    display: flex;
    flex-direction: column;
    background: var(--bg-1);
    min-height: 0;
    /* A long commit message pushes the file list down: the column scrolls. */
    overflow-y: auto;
  }
  .diff-panel {
    flex: 0 0 45%;
    min-height: 0;
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--line);
    background: var(--bg-0);
  }
  .close {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
    flex: none;
  }
  .close:hover {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
</style>
