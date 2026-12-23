<script lang="ts">
  import EmptyState from "../lib/components/EmptyState.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import { relativeTime } from "../lib/format";
  import { route } from "../lib/route.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import type { RecentEntry } from "../lib/types";

  const sameRoot = (a: string, b: string | undefined) => !!b && a.toLowerCase() === b.toLowerCase();

  const isCurrent = (r: RecentEntry) => sameRoot(r.path, repo.summary?.root);

  async function openRecent(r: RecentEntry) {
    if (!r.exists) return;
    if (await repo.open(r.path)) route.go("changes");
  }
</script>

<div class="screen">
  <header class="head">
    <div class="titles">
      <h1>Repositories</h1>
      <p>Open a local Git repository. Cloning from Azure DevOps comes with sign-in.</p>
    </div>
    <button type="button" class="primary" disabled={repo.opening} onclick={() => void repo.pickAndOpen()}>
      <Icon name="folder" size={14} />
      <span>Open folder</span>
    </button>
  </header>

  {#if repo.recents.length === 0}
    <EmptyState
      title="No repositories yet"
      body="Pick a folder that contains a Git repository. It will be listed here next time."
      actionLabel="Open folder"
      busy={repo.opening}
      onaction={() => void repo.pickAndOpen()}
    />
  {:else}
    <section class="recents" aria-labelledby="recents-label">
      <h2 id="recents-label" class="section-label">Recent</h2>
      <ul>
        {#each repo.recents as r, i (r.path)}
          <li class="row">
            <button
              type="button"
              class={["recent", isCurrent(r) && "current", !r.exists && "missing"]}
              disabled={!r.exists || repo.opening}
              aria-current={isCurrent(r) ? "true" : undefined}
              title={r.exists ? r.path : `${r.path} (folder missing)`}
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
            <button
              type="button"
              class="remove"
              aria-label="Remove from recents"
              aria-describedby={`recent-name-${i}`}
              title="Remove from recents (the folder is not touched)"
              onclick={() => void repo.removeRecent(r.path)}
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
    background: var(--panel);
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
    font-size: 20px;
    font-weight: 700;
  }
  .titles p {
    margin: 0;
    color: var(--text-3);
  }
  .primary {
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--primary);
    border: 1px solid var(--primary);
    border-radius: var(--radius-control);
    padding: 8px 16px;
    color: var(--on-signal);
    font-weight: 700;
  }
  .primary:hover:not(:disabled) {
    background: var(--primary-hover);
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
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-3);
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
    border-radius: var(--radius-control);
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
    border-radius: var(--radius-control);
    padding: 6px 10px;
    color: var(--text-3);
    font-size: 12px;
  }
  .remove:hover:not(:disabled) {
    color: var(--text);
    border-color: var(--line-strong);
  }
  .recent:hover:not(:disabled) {
    background: var(--surface);
  }
  .recent.current {
    background: var(--row-selected);
    box-shadow: inset 0 0 0 1px var(--row-selected-line);
  }
  .recent:disabled {
    cursor: not-allowed;
  }
  .tile {
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: var(--radius-control);
    background: var(--repo-tile);
    color: var(--signal-hover);
    font-weight: 700;
    display: grid;
    place-items: center;
  }
  .missing .tile {
    background: var(--surface-raised);
    color: var(--text-4);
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
    color: var(--text);
  }
  .missing .name {
    color: var(--text-3);
  }
  .path {
    font-size: 11px;
    color: var(--text-4);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .missing-badge {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    border-radius: var(--radius-badge);
    padding: 3px 8px;
    font-size: 11px;
    font-weight: 600;
    background: var(--lock-theirs-bg);
    color: var(--lock-theirs-text);
  }
  .open-badge {
    border-radius: var(--radius-badge);
    padding: 3px 8px;
    font-size: 11px;
    font-weight: 600;
    color: var(--signal-text);
    border: 1px solid var(--row-selected-line);
  }
  .when {
    width: 72px;
    flex: none;
    text-align: right;
    font-size: 11px;
    color: var(--text-4);
  }
</style>
