<script lang="ts">
  import { firstClick } from "../lib/clicks";
  import { cloneDialog } from "../lib/components/CloneDialog.svelte";
  import EmptyState from "../lib/components/EmptyState.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import { relativeTime } from "../lib/format";
  import { recentMenu } from "../lib/recentMenu";
  import { route } from "../lib/route.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import type { RecentEntry } from "../lib/types";

  const sameRoot = (a: string, b: string | undefined) => !!b && a.toLowerCase() === b.toLowerCase();

  const isCurrent = (r: RecentEntry) => sameRoot(r.path, repo.summary?.root);

  async function openRecent(r: RecentEntry) {
    if (!r.exists) return;
    if (await repo.open(r.path)) route.go("changes");
  }

  let list: HTMLUListElement | undefined = $state();

  $effect(() => {
    if (list) return recentMenu(list, openRecent);
  });
</script>

<div class="screen">
  <header class="head">
    <div class="titles">
      <h1>Repositories</h1>
      <p>Open a Git repository on this computer, or clone one from its server.</p>
    </div>
    <button type="button" class="second" disabled={repo.opening} onclick={() => (cloneDialog.open = true)}>Clone…</button>
    <button type="button" class="primary" disabled={repo.opening} onclick={() => void repo.pickAndOpen()}>
      <Icon name="folder" size={14} />
      <span>Open folder…</span>
    </button>
  </header>

  {#if repo.recents.length === 0}
    <EmptyState
      title="No repositories yet"
      body="Pick a folder that contains a Git repository. It will be listed here next time."
      actionLabel="Open folder…"
      busy={repo.opening}
      onaction={() => void repo.pickAndOpen()}
    />
  {:else}
    <section class="recents" aria-labelledby="recents-label">
      <h2 id="recents-label" class="section-label">Recent</h2>
      <ul bind:this={list}>
        {#each repo.recents as r, i (r.path)}
          <li class="row" data-recent={i}>
            <button
              type="button"
              class={["recent", isCurrent(r) && "current", !r.exists && "missing"]}
              disabled={!r.exists || repo.opening}
              aria-current={isCurrent(r) ? "true" : undefined}
              title={!r.exists ? `${r.path} (folder missing)` : repo.opening ? "Wait until the repository is open" : r.path}
              onclick={() => void openRecent(r)}
            >
              <span class="tile" aria-hidden="true">{r.name.slice(0, 1).toUpperCase()}</span>
              <span class="text">
                <bdi class="name" id={`recent-name-${i}`}>{r.name}</bdi>
                <bdi class="path mono" dir="ltr">{r.path}</bdi>
              </span>
              {#if !r.exists}
                <span class="missing-badge"><Icon name="alert" size={11} />Folder missing</span>
              {:else if isCurrent(r)}
                <span class="open-badge">Open</span>
              {/if}
              <span class="when">{relativeTime(r.lastOpened)}</span>
            </button>
            {#if !r.exists}
              <button
                type="button"
                class="remove"
                aria-describedby={`recent-name-${i}`}
                disabled={repo.opening}
                onclick={firstClick(() => void repo.locate(r.path))}>Locate…</button
              >
            {/if}
            <button
              type="button"
              class="remove"
              aria-label="Remove from recents"
              aria-describedby={`recent-name-${i}`}
              title="Remove from recents (the folder is not touched)"
              onclick={firstClick(() => void repo.removeRecent(r.path))}
            >
              Remove
            </button>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
</div>

<style>
  .screen {
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--bg-0);
    min-width: 0;
  }
  .head {
    display: flex;
    align-items: flex-end;
    gap: 16px;
    padding: 24px 24px 16px;
    border-bottom: 1px solid var(--line);
  }
  .titles {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-2xl);
    line-height: 1.1;
    letter-spacing: -0.02em;
    font-weight: 750;
  }
  .titles p {
    margin: 0;
    color: var(--fg-2);
  }
  .second {
    padding: 8px 16px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
  }
  .second:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .primary {
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--grad-volt) border-box;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    padding: 8px 16px;
    color: var(--volt-ink);
    font-weight: 700;
  }
  .primary:hover:not(:disabled) {
    filter: brightness(1.07);
  }
  .primary:disabled {
    opacity: 0.6;
  }
  .recents {
    padding: 16px 16px 24px;
    overflow: auto;
    min-height: 0;
  }
  .section-label {
    margin: 0 8px 8px;
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-width: 880px;
  }
  .recent {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 52px;
    padding: 8px;
    border: 0;
    border-radius: var(--r-sm);
    background: transparent;
    text-align: left;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .remove {
    flex: none;
    background: transparent;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    padding: 6px 10px;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .remove:hover:not(:disabled) {
    color: var(--fg-0);
    border-color: var(--line-2);
  }
  .recent:hover:not(:disabled) {
    background: var(--hover-soft);
  }
  .recent.current {
    background: var(--volt-soft);
    box-shadow: inset 0 0 0 1px var(--volt-line);
  }
  .recent:disabled {
    cursor: not-allowed;
    opacity: 0.6;
  }
  .tile {
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: var(--r-sm);
    background: var(--bg-3);
    color: var(--fg-1);
    font-weight: 700;
    display: grid;
    place-items: center;
  }
  .missing .tile {
    background: var(--bg-2);
    color: var(--fg-2);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .name {
    font-weight: 600;
    color: var(--fg-0);
  }
  .missing .name {
    color: var(--fg-2);
  }
  .path {
    font-size: var(--fs-xs);
    color: var(--fg-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .missing-badge {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    border-radius: var(--r-xs);
    padding: 3px 8px;
    font-size: var(--fs-xs);
    font-weight: 600;
    background: var(--warn-soft);
    color: var(--fg-0);
  }
  .missing-badge :global(svg) {
    color: var(--warn);
  }
  .open-badge {
    border-radius: var(--r-xs);
    padding: 3px 8px;
    font-size: var(--fs-xs);
    font-weight: 600;
    color: var(--volt-text);
    border: 1px solid var(--volt-line);
  }
  .when {
    width: 72px;
    flex: none;
    text-align: right;
    font-size: var(--fs-xs);
    color: var(--fg-2);
  }
</style>
