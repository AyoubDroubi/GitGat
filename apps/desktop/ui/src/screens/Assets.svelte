<script lang="ts">
  import { tick } from "svelte";
  import { UNREAL_ATTRIBUTES, kindLabel } from "../lib/asset-kinds";
  import AssetFilters from "../lib/components/AssetFilters.svelte";
  import NoRepository from "../lib/components/NoRepository.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import LockBadge from "../lib/components/LockBadge.svelte";
  import LockabilityBanner from "../lib/components/LockabilityBanner.svelte";
  import VirtualList from "../lib/components/VirtualList.svelte";
  import { elsewhere, elsewhereHint, elsewhereText } from "../lib/stores/elsewhere.svelte";
  import { copyKey, copyPath, copyText, pathItems } from "../lib/copy";
  import { formatBytes, splitPath } from "../lib/format";
  import { letterOf } from "../lib/keys";
  import { menuOn, type MenuEntry } from "../lib/menu";
  import { explorerItem } from "../lib/outside";
  import { route } from "../lib/route.svelte";
  import { assets } from "../lib/stores/assets.svelte";
  import { changes } from "../lib/stores/changes.svelte";
  import { historyItem } from "../lib/stores/finder.svelte";
  import { locks } from "../lib/stores/locks.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import type { AssetRow, LocalChange, LockFilter, MockLock, AssetSort } from "../lib/types";

  /** Lock actions exist only once the lock service does. */
  const KEEPER_HINT = "Coming with Barrage Keeper";
  const ROW = 44;
  const number = new Intl.NumberFormat("en-US");

  let filterInput: HTMLInputElement | undefined = $state();
  let list: { scrollToIndex: (index: number) => void } | undefined = $state();
  let table: HTMLElement | undefined = $state();
  /** The row the keyboard is on. */
  let active = $state(0);
  let visible = $state.raw({ first: 0, last: 1 });
  let copied = $state(false);

  // Every status is also news for this list: a new file, a change, a fetch.
  $effect(() => {
    void changes.view;
    if (repo.summary) void assets.load();
  });

  const summary = $derived(assets.summary);
  const tree = $derived(summary?.tree);
  $effect(() => {
    if (tree) void locks.load(tree);
  });

  const rules = $derived(locks.rules);
  /** The fixture backend sends the lock design; Rust sends no locks yet. */
  const linked = $derived(!!rules?.mockLocks);
  const lockability = $derived(
    assets.error ? { state: "unavailable" as const, ...assets.error } : changes.view?.lockability,
  );
  const facets = $derived(assets.head?.facets ?? null);
  const total = $derived(assets.rows.length);
  const stop = $derived(active >= visible.first && active < visible.last ? active : visible.first);

  // Another filter starts at its first row; opening a level does not move.
  let shownFilters = assets.filters;
  $effect(() => {
    if (assets.filters === shownFilters) return;
    shownFilters = assets.filters;
    active = 0;
    list?.scrollToIndex(0);
  });

  const LOCK_TABS: { id: LockFilter; label: string }[] = [
    { id: "all", label: "All" },
    { id: "mine", label: "Mine" },
    { id: "theirs", label: "Teammates" },
    { id: "free", label: "Free" },
  ];

  const STATUS_NAME: Record<LocalChange["status"], string> = {
    A: "Added",
    M: "Modified",
    D: "Deleted",
    R: "Renamed",
    C: "Copied",
    T: "Type changed",
    "?": "Untracked",
    U: "Conflicted",
  };

  function tone(status: LocalChange["status"]): string {
    if (status === "A") return "added";
    if (status === "D" || status === "U") return "deleted";
    if (status === "?") return "untracked";
    return "modified";
  }

  function sideNote(c: LocalChange): string {
    if (c.staged && c.unstaged) return "staged, changed again";
    return c.staged ? "staged" : "not staged";
  }

  const lockState = (l: MockLock | undefined) =>
    !l ? "lockable" : l.owner === null ? "yours" : l.stale ? "stale" : "theirs";

  /** What opens and closes at this row: a level path, "" for an unknown level, or nothing. */
  function levelOf(row: AssetRow | undefined): string | null {
    if (row?.type === "group") return row.level ?? "";
    return row?.type === "asset" && row.actors ? row.path : null;
  }

  const rowAt = (index: number) => assets.rows.slice(index, index + 1)[0];

  function actorsText(n: number): string {
    return `${number.format(n)} ${n === 1 ? "actor" : "actors"}`;
  }

  async function focusRow(index: number) {
    if (total === 0) return;
    active = Math.max(0, Math.min(total - 1, index));
    list?.scrollToIndex(active);
    await tick();
    table?.querySelector<HTMLElement>(`[data-index="${active}"]`)?.focus();
  }

  function showInChanges(path: string, change: LocalChange) {
    changes.filter = "";
    changes.select({ path, side: change.unstaged ? "unstaged" : "staged" });
    route.go("changes");
  }

  function menuOf(row: AssetRow): MenuEntry[] {
    const level = levelOf(row);
    const path = row.type === "asset" ? row.path : row.level;
    const change = row.type === "asset" ? row.change : null;
    return [
      level !== null && {
        label: row.actors?.expanded ? "Hide actors" : "Show actors",
        keys: "Enter",
        run: () => assets.toggle(level),
      },
      path && change ? { label: "Show in Changes", run: () => showInChanges(path, change) } : null,
      "line",
      path ? explorerItem(path) : null,
      path ? historyItem(path) : null,
      "line",
      ...(path ? pathItems(path) : []),
    ];
  }

  $effect(() => {
    if (!table) return;
    return menuOn(table, "[data-index]", (element) => {
      const index = Number(element.dataset.index);
      const row = rowAt(index);
      if (!row) return null;
      active = index;
      return { items: menuOf(row) };
    });
  });

  function onRowKeydown(e: KeyboardEvent, index: number) {
    const pressed = rowAt(index);
    const path = pressed?.type === "asset" ? pressed.path : pressed?.level;
    const copy = path && e.target === e.currentTarget ? copyKey(e) : null;
    if (copy && path) {
      e.preventDefault();
      copyPath(path, copy === "full");
      return;
    }
    if (e.ctrlKey || e.altKey || e.metaKey || !(e.target instanceof HTMLElement) || !e.target.matches("[role=row]")) return;
    const row = rowAt(index);
    const level = levelOf(row);
    const page = Math.max(1, visible.last - visible.first - 1);
    const target: Record<string, number> = {
      ArrowDown: index + 1,
      ArrowUp: index - 1,
      PageDown: index + page,
      PageUp: index - page,
      Home: 0,
      End: total - 1,
    };
    if (e.key in target) {
      e.preventDefault();
      void focusRow(target[e.key]);
    } else if (level !== null) {
      const open = !!row?.actors?.expanded;
      if (e.key === "Enter" || e.key === " " || e.key === (open ? "ArrowLeft" : "ArrowRight")) {
        e.preventDefault();
        assets.toggle(level);
      }
    } else if (e.key === "ArrowLeft" && row?.type === "asset" && row.nested) {
      // Back to the level, when it is among the rows at hand.
      for (let i = index - 1; i >= 0; i--) {
        const above = rowAt(i);
        if (!above) return;
        if (levelOf(above) === null) continue;
        e.preventDefault();
        void focusRow(i);
        return;
      }
    }
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && ["k", "f"].includes(letterOf(e))) {
      e.preventDefault();
      filterInput?.focus();
      filterInput?.select();
    }
  }

  function refresh() {
    // The status that arrives reloads the list as well.
    void changes.refresh();
    void assets.load();
  }

  async function copyRules() {
    if (!(await copyText(`${UNREAL_ATTRIBUTES}\n`, "Lines copied"))) return;
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

{#snippet header(column: AssetSort, label: string, name = "")}
  {@const on = assets.sort === column}
  <button
    type="button"
    class={["sort", name, on && "on"]}
    aria-pressed={on}
    aria-label={`Sort by ${column}${on ? (assets.descending ? ", descending" : ", ascending") : ""}`}
    onclick={() => assets.sortBy(column)}>{label}{#if on}<span aria-hidden="true"> {assets.descending ? "↓" : "↑"}</span>{/if}</button
  >
{/snippet}

{#snippet unlistedWarning()}
  {#if summary && summary.unlistedTotal > 0}
    <div class="banner warn" role="status" aria-label="Files that can't be checked">
      <Icon name="alert" size={16} />
      <div class="banner-text">
        {#if summary.unlistedTotal === 1}
          1 file has a name Barrage Gate can't use, so it can't tell whether the file is protected. It is not in this list.
        {:else}
          {number.format(summary.unlistedTotal)} files have names Barrage Gate can't use, so it can't tell whether they are
          protected. They are not in this list.
        {/if}
        <details>
          <summary>Show names</summary>
          <ul>
            {#each summary.unlisted as name (name)}<li><bdi class="mono" dir="ltr">{name}</bdi></li>{/each}
          </ul>
          {#if summary.unlistedTotal > summary.unlisted.length}
            <p>and {number.format(summary.unlistedTotal - summary.unlisted.length)} more</p>
          {/if}
        </details>
      </div>
    </div>
  {/if}
{/snippet}

{#if !repo.summary}
  <NoRepository icon="assets" body="Open a local Git repository to see its protected files." />
{:else}
  <div class="screen">
    <header class="head">
      <div class="title">
        <h1>Assets</h1>
        {#if summary}
          <p class="facts">
            {number.format(summary.total)} protected {summary.total === 1 ? "file" : "files"} · rules from
            <code>{summary.source}</code>
            {#if rules && rules.patterns.length > 0}
              · {#each rules.patterns as p (p)}<code class="pattern">{p}</code>{/each}
            {/if}
            {#if rules && rules.nested.length > 0}
              <span title={rules.nested.join("\n")}>
                · more rules in {rules.nested.length} {rules.nested.length === 1 ? "folder" : "folders"}
              </span>
            {/if}
            {#if assets.loading}<span class="updating">· updating…</span>{/if}
          </p>
        {:else}
          <p class="facts">Files marked for locking. Locking does not work yet.</p>
        {/if}
      </div>
      <button type="button" class="btn" disabled={assets.loading && !summary} onclick={refresh}>Refresh</button>
    </header>

    <LockabilityBanner {lockability} page />

    {#if assets.error}
      <div class="failed">
        <p>Protected files can't be listed until their rules and names can be read.</p>
        <button type="button" class="btn" disabled={assets.loading} onclick={refresh}>
          {assets.loading ? "Trying again…" : "Try again"}
        </button>
      </div>
    {:else if !summary}
      <div class="loading" role="status" aria-busy="true">
        <p class="loading-title">Listing protected files…</p>
        <p>The first time takes a while in a very large repository. You can keep working in the other screens.</p>
      </div>
    {:else if summary.total === 0}
      {@render unlistedWarning()}
      <div class="nothing">
        <span class="nothing-tile" aria-hidden="true"><Icon name="shield" size={22} /></span>
        {#if rules && rules.patterns.length + rules.nested.length > 0}
          <h2>No file matches the rules yet</h2>
          <p>
            <code>{summary.source}</code> has rules for protected files, but no file there or in your working tree matches
            them. A matching file appears here as soon as you add it.
          </p>
        {:else if !rules}
          <h2>No protected files</h2>
          <p>No file of <code>{summary.source}</code> is marked as lockable.</p>
        {:else}
          <h2>This repository protects nothing yet</h2>
          <p>
            Unreal assets can't be merged: when two people change the same one, someone's work is lost. Files marked
            <code>lockable</code> are meant to be changed by one person at a time. Gate cannot lock them yet. Add these lines
            to <code>.gitattributes</code> and merge them into <code>{summary.source}</code>.
          </p>
          <pre class="lines" aria-label="Lines for .gitattributes">{UNREAL_ATTRIBUTES}</pre>
          <button type="button" class="btn primary" onclick={() => void copyRules()}>
            <Icon name={copied ? "check" : "copy"} size={14} />
            {copied ? "Copied" : "Copy lines"}
          </button>
          <p class="aside">
            They also move these files to Git LFS. If the repository already has such files outside LFS, agree on that move
            with your team first.
          </p>
        {/if}
      </div>
    {:else}
      {#if !linked}
        <p class="keeper" role="status" aria-label="Lock service">
          <Icon name="lock" size={14} />
          <span>
            <strong>Not linked to Barrage Keeper.</strong> Who holds each file, and locking it, arrive with the link. Until
            then agree with your team before you change one.
          </span>
        </p>
      {/if}
      {@render unlistedWarning()}
      {#if assets.pageError}
        <div class="banner warn" role="alert">
          <Icon name="alert" size={16} />
          <span class="banner-text">These rows couldn't be read: {assets.pageError}</span>
          <button type="button" class="btn small" onclick={() => assets.retry()}>Try again</button>
        </div>
      {/if}

      <div class="body">
        <AssetFilters />
        <div class="main">
          <div class="toolbar">
            <label class="search">
              <Icon name="search" size={14} />
              <input
                bind:this={filterInput}
                value={assets.filters.search}
                aria-label="Search by name or folder"
                placeholder="Name or folder"
                oninput={(e) => assets.filter({ search: e.currentTarget.value })}
                onkeydown={(e) => {
                  if (e.key === "Escape") {
                    if (assets.filters.search) assets.filter({ search: "" });
                    else void focusRow(stop);
                  } else if (e.key === "ArrowDown") {
                    e.preventDefault();
                    void focusRow(stop);
                  }
                }}
              />
              {#if assets.filters.search}
                <button
                  type="button"
                  class="clear"
                  aria-label="Clear the search"
                  title="Clear the search (Esc)"
                  onclick={() => {
                    assets.filter({ search: "" });
                    filterInput?.focus();
                  }}
                >
                  <Icon name="close" size={12} />
                </button>
              {:else}
                <kbd>Ctrl K</kbd>
              {/if}
            </label>
            <button
              type="button"
              class="btn small toggle"
              aria-pressed={assets.filters.changed}
              onclick={() => assets.filter({ changed: !assets.filters.changed })}
            >
              Changed by me <span class="count">{number.format(facets?.changed ?? 0)}</span>
            </button>
            {#if linked}
              <div class="tabs" role="group" aria-label="Filter by lock">
                {#each LOCK_TABS as t (t.id)}
                  <button
                    type="button"
                    class="tab"
                    aria-pressed={assets.filters.lock === t.id}
                    onclick={() => assets.filter({ lock: t.id })}
                  >
                    {t.label}
                    {#if t.id !== "all" && facets?.locks}<span class="count">{number.format(facets.locks[t.id])}</span>{/if}
                  </button>
                {/each}
              </div>
            {/if}
            <span class="grow"></span>
            {#if assets.filtered}
              <button type="button" class="btn small" onclick={() => assets.clearFilters()}>Clear filters</button>
            {/if}
            <span class="matches" role="status" aria-label="Matching files">
              {#if assets.head}{number.format(assets.head.matches)} {assets.head.matches === 1 ? "file" : "files"}{/if}
            </span>
          </div>

          <div class={["table", linked && "with-locks"]} bind:this={table}>
            <div class="thead grid" role="group" aria-label="Sort the assets">
              <span></span><span></span>
              {@render header("name", "NAME")}
              {@render header("kind", "KIND", "kind")}
              {@render header("size", "SIZE", "size")}
              <span class="change-head">{@render header("change", "CHANGE")}</span>
              {#if linked}<span aria-hidden="true">LOCK</span><span></span>{/if}
            </div>
            {#if !assets.head}
              <p class="none" aria-busy="true">Reading rows…</p>
            {:else if total === 0}
              <p class="none">No protected file matches the filters.</p>
            {:else}
              <div class="rows">
                <VirtualList
                  bind:this={list}
                  items={assets.rows}
                  rowHeight={ROW}
                  overscan={8}
                  role="treegrid"
                  label="Protected files"
                  onrange={(first, last) => {
                    visible = { first, last };
                    assets.show(first, last);
                  }}
                >
                  {#snippet row(item: AssetRow | undefined, index: number)}
                    {const level = $derived(levelOf(item))}
                    {const nested = $derived(item?.type === "asset" && item.nested)}
                    <div
                      class={["row", "grid", nested && "nested"]}
                      role="row"
                      tabindex={index === stop ? 0 : -1}
                      data-index={index}
                      data-path={item?.type === "asset" ? item.path : undefined}
                      aria-rowindex={index + 1}
                      aria-level={nested ? 2 : 1}
                      aria-expanded={level === null ? undefined : !!item?.actors?.expanded}
                      aria-busy={item ? undefined : "true"}
                      onfocus={() => (active = index)}
                      onkeydown={(e) => onRowKeydown(e, index)}
                    >
                      {#if item}
                        <span class="expander" role="gridcell">
                          {#if level !== null}
                            <button
                              type="button"
                              tabindex="-1"
                              class={["caret", item.actors?.expanded && "open"]}
                              aria-label="{item.actors?.expanded ? 'Hide' : 'Show'} the actors of {level
                                ? splitPath(level).name
                                : 'an unknown level'}"
                              onclick={() => assets.toggle(level)}><Icon name="chevron" size={12} /></button
                            >
                          {/if}
                        </span>
                        {#if item.type === "group"}
                          <span class="icon" aria-hidden="true"><Icon name="kind-levelActor" size={16} /></span>
                          <span class="file" role="gridcell">
                            <span class="name">
                              {#if item.level}Actors of <bdi dir="ltr">{splitPath(item.level).name}</bdi>{:else}Actors of an
                                unknown level{/if}
                              <span class="actors">{actorsText(item.actors.count)}</span>
                            </span>
                            <span class="folder">
                              {#if item.level}<bdi class="mono" dir="ltr">{splitPath(item.level).folder}</bdi>{:else}Their
                                folders don't tell which level they are in{/if}
                            </span>
                          </span>
                          <span class="kind" role="gridcell">Level actors</span>
                          <span class="size" role="gridcell"></span>
                          <span class="change" role="gridcell">
                            {#if item.actors.changed}{number.format(item.actors.changed)} changed{/if}
                          </span>
                          {#if linked}<span role="gridcell"></span><span role="gridcell"></span>{/if}
                        {:else}
                          {const { name, folder } = $derived(splitPath(item.path))}
                          {const there = $derived(elsewhere.files.get(item.path))}
                          <span class="icon" aria-hidden="true"><Icon name="kind-{item.kind}" size={16} /></span>
                          <span class="file" role="gridcell" title={item.path}>
                            <span class="name">
                              <bdi dir="ltr">{name}</bdi>
                              {#if item.isNew}<span class="tag" title="Not on {summary.source} yet">New</span>{/if}
                              {#if there}<span class="tag newer" title={elsewhereHint(there)}>{elsewhereText(there)}</span>{/if}
                              {#if item.actors}
                                <span class="actors">
                                  {actorsText(item.actors.count)}{item.actors.changed
                                    ? ` · ${number.format(item.actors.changed)} changed`
                                    : ""}
                                </span>
                              {/if}
                            </span>
                            <bdi class="folder mono" dir="ltr">{folder}</bdi>
                          </span>
                          <span class="kind" role="gridcell">{kindLabel(item.kind)}</span>
                          <span class="size" role="gridcell">
                            {#if item.size !== null}{formatBytes(item.size)}{:else}<span
                                title="This copy of the repository doesn't have the file's data">Unknown</span
                              >{/if}
                          </span>
                          <span class="change" role="gridcell">
                            {#if item.change}
                              <span class={["letter", tone(item.change.status)]} aria-hidden="true">{item.change.status}</span>
                              <span class="word" title={sideNote(item.change)}>
                                {STATUS_NAME[item.change.status]}<span class="sr-only">, {sideNote(item.change)}</span>
                              </span>
                            {/if}
                          </span>
                          {#if linked}
                            <span role="gridcell">
                              <LockBadge state={lockState(item.lock)} owner={item.lock?.owner ?? undefined} age={item.lock?.age} />
                            </span>
                            <span class="actions" role="gridcell">
                              {#if !item.lock}
                                <button type="button" class="btn small" disabled title={KEEPER_HINT} aria-label="Lock {name}">Lock</button>
                              {:else if item.lock.owner === null}
                                <button type="button" class="btn small" disabled title={KEEPER_HINT} aria-label="Unlock {name}">Unlock</button>
                              {:else}
                                <button
                                  type="button"
                                  class="btn small"
                                  disabled
                                  title={KEEPER_HINT}
                                  aria-label="Ask {item.lock.owner} to unlock {name}">Ask</button
                                >
                                {#if item.lock.stale}
                                  <button
                                    type="button"
                                    class="btn small force"
                                    disabled
                                    title={KEEPER_HINT}
                                    aria-label="Force unlock {name}">Force unlock</button
                                  >
                                {/if}
                              {/if}
                            </span>
                          {/if}
                        {/if}
                      {:else}
                        <span class="pending" role="gridcell">{assets.pageError ? "Not read" : "Reading…"}</span>
                      {/if}
                    </div>
                  {/snippet}
                </VirtualList>
              </div>
            {/if}
          </div>
        </div>
      </div>
    {/if}
  </div>
{/if}

<style>
  .screen {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    background: var(--bg-0);
  }
  .head {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 18px 28px;
    border-bottom: 1px solid var(--line);
  }
  .title {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-2xl);
    font-weight: 750;
    line-height: 1.1;
    letter-spacing: -0.02em;
  }
  .facts {
    margin: 0;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .facts code {
    color: var(--fg-1);
  }
  .pattern + .pattern {
    margin-left: 8px;
  }
  /* Most updates take a moment only: say so when one does not. */
  .updating {
    animation: appear 1ms 600ms both;
  }
  @keyframes appear {
    from {
      opacity: 0;
    }
  }
  .grow {
    flex: 1;
  }
  .btn {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 8px 14px;
    color: var(--fg-0);
    white-space: nowrap;
  }
  .btn:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .btn:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
  }
  .btn.primary {
    background: var(--grad-volt) border-box;
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 700;
    padding: 8px 16px;
  }
  .btn.primary:hover {
    filter: brightness(1.07);
  }
  .btn.small {
    background: transparent;
    padding: 6px 12px;
    font-size: var(--fs-sm);
  }
  .btn.small:hover:not(:disabled) {
    background: var(--bg-3);
  }
  .btn.toggle[aria-pressed="true"] {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .btn.force {
    border-color: color-mix(in srgb, var(--err) 45%, transparent);
    color: var(--err);
  }
  .btn.force:disabled {
    border-color: var(--line-2);
    color: var(--fg-2);
  }
  .count {
    color: var(--fg-2);
    font-variant-numeric: tabular-nums;
  }
  [aria-pressed="true"] > .count {
    color: var(--fg-1);
  }
  .banner {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    margin: 12px 28px;
    padding: 12px 16px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    font-size: var(--fs-sm);
    line-height: 1.5;
    flex: none;
  }
  .banner.warn {
    border-color: color-mix(in srgb, var(--warn) 30%, transparent);
    background: var(--warn-soft);
    color: var(--fg-0);
  }
  .banner > :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--warn);
  }
  .banner-text {
    flex: 1;
    min-width: 0;
  }
  details {
    margin-top: 4px;
  }
  summary {
    cursor: pointer;
    width: max-content;
    font-weight: 600;
  }
  details ul {
    max-height: 140px;
    overflow-y: auto;
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
    overflow-wrap: anywhere;
  }
  details p {
    margin: 4px 0 0;
  }
  .keeper {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 0;
    padding: 10px 28px;
    border-bottom: 1px solid var(--line);
    background: var(--bg-1);
    color: var(--fg-1);
    font-size: var(--fs-sm);
    flex: none;
  }
  .keeper :global(svg) {
    flex: none;
    color: var(--fg-2);
  }
  .keeper strong {
    color: var(--fg-0);
    font-weight: 600;
  }
  .loading,
  .failed {
    padding: 24px 28px;
    color: var(--fg-2);
  }
  .loading p,
  .failed p {
    margin: 0 0 12px;
  }
  .loading .loading-title {
    margin-bottom: 4px;
    color: var(--fg-0);
    font-weight: 600;
  }
  .nothing {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: 48px 24px;
    text-align: center;
  }
  .nothing-tile {
    width: 52px;
    height: 52px;
    flex: none;
    border-radius: var(--r-md);
    background: var(--bg-2);
    border: 1px solid var(--line-2);
    color: var(--volt-text);
    display: grid;
    place-items: center;
  }
  .nothing h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
    font-weight: 600;
  }
  .nothing p {
    margin: 0;
    max-width: 520px;
    color: var(--fg-1);
  }
  .nothing .aside {
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .lines {
    margin: 0;
    max-width: 100%;
    overflow-x: auto;
    flex: none;
    padding: 12px 16px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    background: var(--bg-1);
    color: var(--fg-0);
    font-size: var(--fs-sm);
    text-align: start;
    user-select: text;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    container-type: inline-size;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 10px 16px;
    flex: none;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 10px;
    width: 240px;
    color: var(--fg-2);
  }
  .search:focus-within {
    outline: 2px solid var(--volt-text);
    outline-offset: 2px;
  }
  .search input {
    flex: 1;
    min-width: 0;
    background: transparent;
    border: 0;
    outline: none;
    color: var(--fg-0);
    padding: 0;
  }
  .search .clear {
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
  .search .clear:hover {
    background: var(--hover-soft);
    color: var(--fg-0);
  }
  .search input::placeholder {
    color: var(--fg-2);
  }
  kbd {
    font-family: var(--font-ui);
    font-size: var(--fs-xs);
    color: var(--fg-2);
  }
  .tabs {
    display: flex;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 2px;
  }
  .tab {
    background: transparent;
    border: 0;
    border-radius: var(--r-xs);
    padding: 5px 10px;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .tab[aria-pressed="true"] {
    background: var(--bg-4);
    color: var(--fg-0);
  }
  .matches {
    color: var(--fg-2);
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
  }
  .table {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--line);
  }
  .grid {
    display: grid;
    grid-template-columns: 20px 20px minmax(0, 1fr) 96px 76px 104px;
    column-gap: 10px;
    align-items: center;
    padding: 0 16px 0 10px;
  }
  .with-locks .grid {
    grid-template-columns: 20px 20px minmax(0, 1fr) 96px 76px 104px 120px 164px;
  }
  /* The headings give up the same width as the rows do to their scrollbar. */
  .thead,
  .rows :global(.viewport) {
    scrollbar-gutter: stable;
  }
  .thead {
    overflow: hidden;
    flex: none;
    height: 30px;
    background: var(--bg-1);
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    color: var(--fg-2);
  }
  .sort {
    padding: 0;
    overflow: hidden;
    background: none;
    border: 0;
    color: inherit;
    font: inherit;
    letter-spacing: inherit;
    text-align: start;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sort.size {
    text-align: end;
  }
  .sort:hover,
  .sort.on {
    color: var(--fg-0);
  }
  .rows {
    flex: 1;
    min-height: 0;
  }
  .row {
    height: 100%;
    border-top: 1px solid var(--line);
  }
  .row:hover {
    background: var(--hover-soft);
  }
  .row:focus-visible {
    outline-offset: -2px;
  }
  .row.nested .icon {
    margin-inline-start: 14px;
  }
  .row.nested .file {
    padding-inline-start: 14px;
  }
  .expander,
  .icon {
    display: grid;
    place-items: center;
    color: var(--fg-2);
  }
  .caret {
    display: grid;
    place-items: center;
    width: 20px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--r-xs);
    background: transparent;
    color: var(--fg-1);
  }
  .caret:hover {
    background: var(--bg-4);
  }
  .caret.open :global(svg) {
    transform: rotate(90deg);
  }
  .file {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-weight: 500;
    white-space: nowrap;
  }
  .name > bdi {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .actors,
  .tag {
    flex: none;
    color: var(--fg-2);
    font-size: var(--fs-xs);
    font-weight: 400;
  }
  .tag {
    border: 1px solid var(--line-3);
    border-radius: var(--r-xs);
    padding: 0 5px;
    color: var(--fg-1);
  }
  .tag.newer {
    border-color: color-mix(in srgb, var(--warn) 40%, transparent);
    background: var(--warn-soft);
    color: var(--warn-text);
  }
  .folder {
    color: var(--fg-2);
    font-size: var(--fs-xs);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .row .kind,
  .change {
    color: var(--fg-1);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  .size {
    text-align: end;
  }
  .row .size {
    color: var(--fg-1);
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .change {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }
  .actions .btn {
    padding: 4px 9px;
  }
  .letter {
    font-family: var(--font-mono);
    font-weight: 600;
  }
  .letter.added {
    color: var(--status-added);
  }
  .letter.deleted {
    color: var(--status-deleted);
  }
  .letter.modified {
    color: var(--status-modified);
  }
  .letter.untracked {
    color: var(--status-untracked);
  }
  .pending {
    grid-column: 3 / -1;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .none {
    margin: 0;
    padding: 16px;
    color: var(--fg-2);
    border-top: 1px solid var(--line);
  }
  /* With locks a narrow window keeps the name readable: the icon still tells the kind, and the letter the change. */
  @container (max-width: 860px) {
    .with-locks .grid {
      grid-template-columns: 20px 20px minmax(0, 1fr) 64px 20px 116px 140px;
    }
    .with-locks .kind,
    .with-locks .word {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip: rect(0 0 0 0);
    }
  }
  /* Large text: the name is worth more than the size. */
  @container (max-width: 860px) {
    /* Stays in its column: the rows keep a sign there. */
    .with-locks .thead .change-head {
      overflow: hidden;
      clip-path: inset(50%);
    }
  }
  @container (max-width: 640px) {
    .grid {
      grid-template-columns: 20px 20px minmax(0, 1fr) 76px 104px;
    }
    .with-locks .grid {
      grid-template-columns: 20px 20px minmax(120px, 1fr) 20px 110px 132px;
      column-gap: 8px;
    }
    .kind,
    .with-locks .size {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip: rect(0 0 0 0);
    }
  }
</style>
