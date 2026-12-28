<script lang="ts">
  import { tick } from "svelte";
  import { copyKey, copyText } from "../copy";
  import { exactTime, historyDate, splitPath } from "../format";
  import { ROW_HEIGHT } from "../graph";
  import { menuOn } from "../menu";
  import { finder } from "../stores/finder.svelte";
  import type { FoundCommit } from "../types";
  import EmptyState from "./EmptyState.svelte";
  import VirtualList from "./VirtualList.svelte";

  let {
    onenter,
    onrevert,
    onput,
  }: {
    /** Enter on a row: to its details. */
    onenter: () => void;
    onrevert: (row: FoundCommit) => void;
    /** The listed file as a commit had it, back in the folder. */
    onput: (path: string, row: FoundCommit) => void;
  } = $props();

  let listEl: HTMLDivElement | undefined = $state();
  let list: { scrollToIndex(i: number): void } | undefined = $state();
  let visible = $state.raw({ first: 0, last: 1 });

  const stop = $derived(finder.index >= visible.first && finder.index < visible.last ? finder.index : visible.first);
  const text = $derived(finder.text.trim());

  export async function focusRow(index: number): Promise<void> {
    if (index < 0 || index >= finder.rows.length) return;
    list?.scrollToIndex(index);
    await tick();
    listEl?.querySelector<HTMLElement>(`[data-index="${index}"]`)?.focus();
  }

  /** The words that were looked for, apart from the text around them. */
  function pieces(summary: string): { text: string; hit: boolean }[] {
    const words = text.split(/\s+/).filter(Boolean).map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
    if (words.length === 0) return [{ text: summary, hit: false }];
    return summary
      .split(new RegExp(`(${words.join("|")})`, "gi"))
      .map((part, i) => ({ text: part, hit: i % 2 === 1 }))
      .filter((p) => p.text);
  }

  /** The other name that the file had then. */
  const formerName = (row: FoundCommit) => (row.path && row.path !== finder.path ? row.path : null);

  $effect(() => {
    if (!listEl) return;
    return menuOn(listEl, "[data-row-button]", (element) => {
      const at = Number(element.dataset.index);
      const row = finder.rows[at];
      if (!row) return null;
      finder.select(at);
      const path = finder.path;
      return {
        items: [
          { label: "Copy commit ID", keys: "Ctrl+C", run: () => void copyText(row.id, "Commit ID copied") },
          "line",
          path !== null && { label: "Put this version in the folder…", run: () => onput(path, row) },
          { label: "Revert this commit…", why: row.parents.length > 1 ? "it is a merge" : undefined, run: () => onrevert(row) },
        ],
      };
    });
  });

  function onkeydown(e: KeyboardEvent) {
    if (!(e.target instanceof HTMLElement) || !e.target.matches("[data-row-button]")) return;
    const at = Number(e.target.dataset.index);
    if (copyKey(e) === "short") {
      e.preventDefault();
      void copyText(finder.rows[at].id, "Commit ID copied");
      return;
    }
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const page = Math.max(1, visible.last - visible.first - 1);
    const end = finder.rows.length - 1;
    const steps: Record<string, number> = { ArrowDown: at + 1, ArrowUp: at - 1, PageDown: at + page, PageUp: at - page, Home: 0, End: end };
    if (e.key === "Enter") {
      if (finder.index !== at) finder.select(at);
      void tick().then(onenter);
    } else if (e.key in steps) {
      const next = Math.max(0, Math.min(end, steps[e.key]));
      finder.select(next);
      void focusRow(next);
    } else return;
    e.preventDefault();
  }
</script>

{#if finder.error && finder.rows.length === 0}
  <div class="fill" role="alert">
    <EmptyState icon="alert" title="Can't read the history" body={finder.error} actionLabel="Try again" onaction={() => finder.again()} />
  </div>
{:else if finder.rows.length === 0 && finder.running}
  <div class="fill loading" aria-busy="true">{finder.path === null ? "Searching…" : "Reading the history of the file…"}</div>
{:else if finder.rows.length === 0}
  <div class="fill">
    {#if finder.path !== null}
      <EmptyState
        icon="history"
        title="No commits of this file"
        body="No commit of the branch you are on has changed it."
        actionLabel="All commits"
        onaction={() => finder.close()}
      />
    {:else}
      <EmptyState
        icon="history"
        title="No commit matches “{text}”"
        body="Gate looked at messages, authors and commit IDs."
        actionLabel="Clear"
        onaction={() => finder.close()}
      />
    {/if}
  </div>
{:else}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="list" bind:this={listEl} {onkeydown}>
    <VirtualList
      bind:this={list}
      items={finder.rows}
      rowHeight={ROW_HEIGHT}
      overscan={10}
      label={finder.path === null ? "Commits found" : "Commits of the file"}
      onrange={(first, last) => {
        visible = { first, last };
        if (finder.rows.length - last < 2 * (last - first)) void finder.more();
      }}
    >
      {#snippet row(r: FoundCommit, i: number)}
        {@const former = formerName(r)}
        <button
          type="button"
          class={["row", finder.index === i && "selected"]}
          data-row-button
          data-index={i}
          tabindex={i === stop ? 0 : -1}
          aria-current={finder.index === i ? "true" : undefined}
          aria-label={[r.summary, former && `then ${former}`, r.authorName, historyDate(r.time), r.shortId].filter(Boolean).join(", ")}
          onclick={() => finder.select(i)}
        >
          <span class="message">
            <bdi class="summary" title={r.summary}>{#each pieces(r.summary) as p, n (n)}{#if p.hit}<mark>{p.text}</mark>{:else}{p.text}{/if}{/each}</bdi>
            {#if former}<span class="former" title={former}>then <bdi dir="ltr">{splitPath(former).name}</bdi></span>{/if}
          </span>
          <bdi class="author" title={r.authorName}>{r.authorName}</bdi>
          <span class="date" title={exactTime(r.time)}>{historyDate(r.time)}</span>
          <span class="hash mono">{r.shortId}</span>
        </button>
      {/snippet}
    </VirtualList>
  </div>
  {#if finder.error}
    <div class="more" role="alert">{finder.error} <button type="button" class="link" onclick={() => finder.again()}>Try again</button></div>
  {/if}
{/if}

<style>
  .fill,
  .list {
    flex: 1;
    min-height: 0;
  }
  .loading {
    display: grid;
    place-items: center;
    color: var(--fg-2);
  }
  .row {
    position: relative;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 110px 84px 60px;
    column-gap: 12px;
    align-items: center;
    width: 100%;
    height: 44px;
    padding: 0 20px;
    background: transparent;
    border: 0;
    border-radius: 0;
    color: var(--fg-0);
    text-align: left;
  }
  @container (max-width: 640px) {
    .row {
      grid-template-columns: minmax(0, 1fr) 90px 80px;
    }
    .hash {
      display: none;
    }
  }
  @container (max-width: 520px) {
    .row {
      grid-template-columns: minmax(0, 1fr) 80px;
    }
    .author {
      display: none;
    }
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
    align-items: baseline;
    min-width: 0;
  }
  .summary,
  .author,
  .former {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .former {
    flex: 0 1 auto;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .author {
    color: var(--fg-1);
  }
  .date,
  .hash {
    color: var(--fg-2);
    white-space: nowrap;
  }
  mark {
    background: var(--volt-soft);
    color: var(--volt-text);
    font-weight: 600;
  }
  .more {
    flex: none;
    padding: 6px 20px;
    border-top: 1px solid var(--line);
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--volt-text);
    font: inherit;
    font-weight: 600;
  }
</style>
