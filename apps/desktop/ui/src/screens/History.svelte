<script lang="ts">
  import { tick, untrack } from "svelte";
  import CommitDetails from "../lib/components/CommitDetails.svelte";
  import CompareCard from "../lib/components/CompareCard.svelte";
  import DiffView from "../lib/components/DiffView.svelte";
  import FoundList from "../lib/components/FoundList.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import EmptyState from "../lib/components/EmptyState.svelte";
  import NoRepository from "../lib/components/NoRepository.svelte";
  import GraphCanvas from "../lib/components/GraphCanvas.svelte";
  import NewTagDialog from "../lib/components/NewTagDialog.svelte";
  import PutVersionDialog from "../lib/components/PutVersionDialog.svelte";
  import RevertDialog from "../lib/components/RevertDialog.svelte";
  import RefChip from "../lib/components/RefChip.svelte";
  import Splitter from "../lib/components/Splitter.svelte";
  import TopBar from "../lib/components/TopBar.svelte";
  import VirtualList from "../lib/components/VirtualList.svelte";
  import { commitDescription } from "../lib/api";
  import { copyKey, copyText } from "../lib/copy";
  import { exactTime, historyDate, splitPath } from "../lib/format";
  import { laneX, ROW_HEIGHT } from "../lib/graph";
  import { letterOf } from "../lib/keys";
  import { menuOn } from "../lib/menu";
  import { route } from "../lib/route.svelte";
  import { branches } from "../lib/stores/branches.svelte";
  import { finder } from "../lib/stores/finder.svelte";
  import { history } from "../lib/stores/history.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import { toasts } from "../lib/stores/toast.svelte";
  import { view } from "../lib/view.svelte";
  import type { FoundCommit, HistoryRow } from "../lib/types";

  /** Lanes beyond this many are clipped (the column would crowd the message). */
  const MAX_LANES = 9;
  /** Names up to this long ("main", "v0.3.0") are never cut: little would be left. */
  const SHORT_REF = 8;
  /** More labels than this are only counted; the details have them all. */
  const MAX_REFS = 2;

  let listEl: HTMLDivElement | undefined = $state();
  let list: { scrollToIndex(i: number): void } | undefined = $state();
  let diffView: { focusBody(): void } | undefined = $state();
  let details: { focus(): void; focusFile(path: string): Promise<void> } | undefined = $state();
  let revertDialog: { ask(row: HistoryRow): Promise<void> } | undefined = $state();
  let tagDialog: { ask(row: HistoryRow): Promise<void> } | undefined = $state();
  let putDialog: { ask(path: string, row: FoundCommit): Promise<void> } | undefined = $state();
  let found: { focusRow(i: number): Promise<void> } | undefined = $state();
  let searchInput: HTMLInputElement | undefined = $state();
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
  const many = (n: number) => `${n.toLocaleString("en-US")} ${n === 1 ? "commit" : "commits"}`;
  const countLabel = $derived(
    finder.path !== null
      ? finder.running && finder.rows.length === 0
        ? ""
        : `${many(finder.rows.length)}${finder.hasMore ? " or more" : ""}`
      : finder.active
        ? `${finder.rows.length.toLocaleString("en-US")} found in ${many(finder.looked)}${finder.running ? " so far" : finder.stopped ? ", not searched to the end" : ""}`
        : history.loaded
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

  const copyId = (r: HistoryRow) => void copyText(r.id, "Commit ID copied");

  function newBranchAt(r: HistoryRow) {
    branches.wantedStart = { id: r.id, label: `${r.shortId} ${r.summary}` };
    branches.wanted = "";
    route.go("branches");
  }

  // Asked for from another screen.
  $effect(() => {
    const id = history.wanted;
    if (id === null || !history.loaded) return;
    untrack(() => {
      history.wanted = null;
      void goToParent(id);
    });
  });

  async function copyMessage(r: HistoryRow) {
    let description: string;
    try {
      description = await commitDescription(r.id);
    } catch {
      toasts.error({ message: "Could not read the whole message" });
      return;
    }
    await copyText(description ? `${r.summary}\n\n${description}` : r.summary, "Message copied");
  }

  $effect(() => {
    if (!listEl) return;
    return menuOn(listEl, "[data-row-button]", (row) => {
      const at = Number(row.dataset.index);
      const r = history.rows[at];
      if (!r) return null;
      if (history.selectedIndex !== at) history.select(at);
      return {
        items: [
          { label: "Copy commit ID", keys: "Ctrl+C", run: () => copyId(r) },
          { label: "Copy message", run: () => void copyMessage(r) },
          "line",
          { label: "New branch from here…", run: () => newBranchAt(r) },
          { label: "New tag here…", run: () => void tagDialog?.ask(r) },
          "line",
          {
            label: "Revert this commit…",
            why: r.parents.length > 1 ? "it is a merge" : undefined,
            run: () => void revertDialog?.ask(r),
          },
        ],
      };
    });
  });

  function onListKeydown(e: KeyboardEvent) {
    if (!(e.target instanceof HTMLElement) || !e.target.matches("[data-row-button]")) return;
    const copied = history.rows[Number(e.target.dataset.index)];
    if (copied && copyKey(e) === "short") {
      e.preventDefault();
      copyId(copied);
      return;
    }
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    let next: number | null = null;
    if (e.key === "ArrowDown") next = history.move(1);
    else if (e.key === "ArrowUp") next = history.move(-1);
    else if (e.key === "Home") next = history.move(-history.rows.length);
    else if (e.key === "PageDown") next = history.move(Math.max(1, visible.last - visible.first - 1));
    else if (e.key === "PageUp") next = history.move(-Math.max(1, visible.last - visible.first - 1));
    else if (e.key === "End") {
      e.preventDefault();
      void goToEnd();
      return;
    } else if (e.key === "Enter") {
      e.preventDefault();
      const at = Number(e.target.dataset.index);
      if (history.selectedIndex !== at) history.select(at);
      void tick().then(() => details?.focus());
      return;
    } else return;
    e.preventDefault();
    void focusRow(next);
  }

  /** The last loaded commit, then the last of one page more. */
  async function goToEnd() {
    const more = history.hasMore;
    const at = history.move(history.rows.length);
    void focusRow(at);
    if (!more) return;
    const id = history.selected?.id;
    await history.loadMore();
    // Somebody who moved on meanwhile is not taken along.
    if (history.selected?.id === id) void focusRow(history.move(history.rows.length));
  }

  async function goToParent(id: string) {
    finder.close();
    await tick();
    const found = await history.find(id);
    if (found === "missing") toasts.info(`${id.slice(0, 7)} is not among the commits read so far. Scroll down to read more.`);
    if (found !== "found") return;
    const at = history.indexOf(id);
    history.select(at);
    void focusRow(at);
  }

  /** The versions that the diff of the open file compares. */
  const renamedFrom = $derived(history.files?.files.find((f) => f.path === history.selectedFile)?.renamedFrom ?? null);
  /** An asset that Unreal Editor can compare. */
  const compared = $derived.by(() => {
    const { selectedFile: path, selected } = history;
    return path && selected && /\.uasset$/i.test(path) ? { type: "commit" as const, id: selected.id, path } : null;
  });
  const pictures = $derived.by(() => {
    const { selectedFile: path, selected } = history;
    if (!path || !selected) return null;
    const old = renamedFrom ?? path;
    return { before: { path: old, at: `${selected.id}^` }, now: { path, at: selected.id } };
  });

  /** The keyboard goes along only while it is still where Enter was pressed. */
  async function openFile(path: string) {
    const from = document.activeElement;
    await history.selectFile(path);
    await tick();
    if (history.selectedFile === path && document.activeElement === from) diffView?.focusBody();
  }

  function closeDiff() {
    const path = history.selectedFile;
    history.closeFile();
    if (path) void details?.focusFile(path);
  }

  /** Escape goes one step back: diff, file, commit. */
  function onPanesKeydown(e: KeyboardEvent) {
    if (e.key !== "Escape" || e.defaultPrevented) return;
    if (history.selectedFile) closeDiff();
    else if (e.target instanceof HTMLElement && e.target.closest(".details")) {
      if (finder.active) void found?.focusRow(finder.index);
      else void focusRow(history.selectedIndex);
    } else if (finder.active) leaveFinder();
    else return;
    e.preventDefault();
  }

  function leaveFinder() {
    finder.close();
    searchInput?.focus();
  }

  function onSearchKeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && finder.active) leaveFinder();
    else if (e.key === "ArrowDown" && finder.active) {
      finder.select(0);
      void found?.focusRow(0);
    } else return;
    e.preventDefault();
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if (!e.ctrlKey || e.altKey || e.shiftKey || !["k", "f"].includes(letterOf(e))) return;
    if (!searchInput || document.querySelector("dialog[open]")) return;
    e.preventDefault();
    searchInput.focus();
    searchInput.select();
  }

  const rowLabel = (r: HistoryRow) =>
    [r.summary, ...r.refs.map((x) => x.name), r.authorName, historyDate(r.time), r.shortId].join(", ");
</script>

<svelte:window onkeydown={onWindowKeydown} />

<RevertDialog bind:this={revertDialog} />
<NewTagDialog bind:this={tagDialog} />
<PutVersionDialog bind:this={putDialog} />

{#if !repo.summary}
  <NoRepository icon="history" body="Open a local Git repository to see its history." />
{:else}
  <div class="screen">
    <TopBar title="History">
      <span class="count" role="status" title={countLabel}>{countLabel}</span>
      {#if finder.running && finder.path === null && finder.looked > 0}
        <button type="button" class="link" onclick={() => finder.stop()}>Cancel</button>
      {/if}
      <label class="find">
        <Icon name="search" size={14} />
        <input
          bind:this={searchInput}
          value={finder.text}
          oninput={(e) => finder.search(e.currentTarget.value)}
          onkeydown={onSearchKeydown}
          aria-label="Search the history"
          placeholder="Message, author or commit ID"
          dir="auto"
          autocomplete="off"
          spellcheck="false"
        />
        {#if finder.text}
          <button type="button" class="clear" aria-label="Clear the search" title="Clear the search (Esc)" onclick={leaveFinder}>
            <Icon name="close" size={12} />
          </button>
        {:else}<kbd>Ctrl K</kbd>{/if}
      </label>
    </TopBar>

    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="panes" onkeydown={onPanesKeydown}>
      <section class="commits" aria-label="Commits">
        {#if finder.path !== null}
          <div class="of-file">
            <strong title={finder.path}>History of <bdi dir="ltr">{splitPath(finder.path).name}</bdi></strong>
            <button type="button" class="btn" onclick={leaveFinder}>All commits</button>
          </div>
        {/if}
        <div class={["columns", finder.active && "flat"]} aria-hidden="true">
          {#if !finder.active}<span style:width="{graphWidth}px">Graph</span>{/if}<span>Message</span><span class="author-head">Author</span><span>Date</span><span class="hash">Commit</span>
        </div>

        {#if finder.active}
          <FoundList
            bind:this={found}
            onenter={() => details?.focus()}
            onput={(path, row) => void putDialog?.ask(path, row)}
            onrevert={(row) => void revertDialog?.ask({ ...row, refs: [], graph: { column: 0, parentColumns: [], width: 1 } })}
          />
        {:else if history.error && !history.loaded}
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
          <div class="fill loading" aria-busy="true" aria-live="polite">Reading the history…</div>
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
                        {#each r.refs.slice(0, MAX_REFS) as ref (ref.kind + ref.name)}
                          <span class={["ref", ref.name.length <= SHORT_REF && "whole"]}><RefChip label={ref} /></span>
                        {/each}
                        {#if r.refs.length > MAX_REFS}
                          <span class="more-refs" title={r.refs.slice(MAX_REFS).map((x) => x.name).join(", ")}>+{r.refs.length - MAX_REFS}</span>
                        {/if}
                      </span>
                    {/if}
                    <bdi class="summary" title={r.summary}>{r.summary}</bdi>
                  </span>
                  <bdi class="author" title={r.authorName}>{r.authorName}</bdi>
                  <span class="date" title={exactTime(r.time)}>{historyDate(r.time)}</span>
                  <span class="hash mono">{r.shortId}</span>
                </button>
              {/snippet}
            </VirtualList>
          </div>
          {#if history.loading}
            <div class="more" aria-live="polite">Reading more commits…</div>
          {/if}
        {/if}
        {#if history.selectedFile}
          <section class="diff-panel" aria-label="Diff of {history.selectedFile}">
            {#snippet comparison()}
              {#if compared}<CompareCard target={compared} />{/if}
            {/snippet}
            <DiffView
              bind:this={diffView}
              bind:mode={view.diff}
              diff={history.fileDiff}
              path={history.selectedFile}
              loading={history.fileDiffLoading}
              fullLoading={history.fileDiffLoading && !history.fileDiffFull}
              onshowfull={() => void history.showFullFileDiff()}
              onspaces={() => void history.reloadFileDiff()}
              {pictures}
              {renamedFrom}
              compare={compared ? comparison : undefined}
              failed={history.fileDiffFailed}
              onretry={() => history.selectedFile && void history.selectFile(history.selectedFile)}
            >
              {#snippet actions()}
                <button type="button" class="close" onclick={closeDiff}>Close</button>
              {/snippet}
            </DiffView>
          </section>
        {/if}
      </section>

      <Splitter
        label="Width of the commit details"
        value={view.details}
        min={240}
        pane="after"
        onchange={(w) => (view.details = w)}
      />

      <aside
        class="details"
        aria-label="Commit details"
        style:width={view.details === null ? undefined : `${view.details}px`}
      >
        {#if history.selected}
          <CommitDetails
            bind:this={details}
            row={history.selected}
            description={history.description}
            descriptionFailed={history.descriptionFailed}
            files={history.files}
            filesLoading={history.filesLoading}
            filesError={history.filesError}
            selectedFile={history.selectedFile}
            looking={history.looking}
            onparent={(id) => void goToParent(id)}
            onstoplooking={() => history.stopLooking()}
            onfile={(path) => void history.selectFile(path)}
            onopen={(path) => void openFile(path)}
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
    /* Gives way before the search does; its title says it in full. */
    flex: 0 1000 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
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
  .columns.flat {
    grid-template-columns: minmax(0, 1fr) 110px 84px 60px;
  }
  @container (max-width: 640px) {
    .columns.flat {
      grid-template-columns: minmax(0, 1fr) 90px 80px;
    }
  }
  @container (max-width: 520px) {
    .columns.flat {
      grid-template-columns: minmax(0, 1fr) 80px;
    }
  }
  .of-file {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 20px;
    border-bottom: 1px solid var(--line);
  }
  .of-file strong {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--volt-text);
    font: inherit;
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  .find {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 280px;
    min-width: 180px;
    margin-inline-start: auto;
    padding: 7px 10px;
    background: var(--bg-2);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-2);
  }
  .find:focus-within {
    outline: 2px solid var(--volt-text);
    outline-offset: 2px;
  }
  .find input {
    flex: 1;
    min-width: 0;
    padding: 0;
    background: transparent;
    border: 0;
    outline: none;
    color: var(--fg-0);
  }
  .find input::placeholder,
  .find kbd {
    color: var(--fg-2);
  }
  .find kbd {
    font-family: var(--font-ui);
    font-size: var(--fs-xs);
  }
  .find .clear {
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
  .more-refs {
    flex: none;
    color: var(--fg-2);
    font-size: var(--fs-xs);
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
    max-width: 60%;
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
