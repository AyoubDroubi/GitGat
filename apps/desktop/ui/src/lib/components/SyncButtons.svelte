<script lang="ts">
  import { branches } from "../stores/branches.svelte";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";
  import { RUNNING_LABEL, sync } from "../stores/sync.svelte";
  import type { SyncOp } from "../stores/sync.svelte";

  const head = $derived(repo.head);
  const pushLabel = $derived(
    head && (!head.upstream || head.gone) ? "Publish branch" : head && head.ahead > 0 ? `Push ${head.ahead}` : "Push",
  );
  const labels = $derived<Record<SyncOp, string>>({ fetch: "Fetch", pull: "Pull", push: pushLabel });
  const ops: SyncOp[] = ["fetch", "pull", "push"];

  /** Why Pull cannot run on this branch (shown as the button title). */
  const pullBlocked = $derived(
    changes.gitLocked
      ? "git can't pull until the file index.lock is gone: see Changes"
      : !head
      ? repo.summary?.detachedAt
        ? "No branch is checked out: switch to one to pull"
        : repo.summary?.branch
          ? null // No commits yet, but the remote may have some.
          : "This branch has no commits yet"
      : head.gone
        ? "The upstream branch is gone on the remote: nothing to pull"
        : !head.upstream
          ? "This branch has no upstream yet: publish it first"
          : null,
  );

  function disabled(op: SyncOp): boolean {
    // A branch switch rewrites the working tree: no sync may start meanwhile.
    if (!repo.summary || sync.running || sync.detecting || branches.switching) return true;
    if (op === "pull") return pullBlocked !== null;
    // Push works on a branch; a detached HEAD has none.
    return op === "push" && !head;
  }
</script>

<div class="sync" role="group" aria-label="Sync with origin">
  {#each ops as op (op)}
    <button
      type="button"
      class={["btn", op === "push" && "primary-soft", sync.running === op && "active"]}
      disabled={disabled(op)}
      aria-busy={sync.running === op ? "true" : undefined}
      title={op === "pull" ? (pullBlocked ?? undefined) : undefined}
      onclick={() => void sync.run(op)}
    >
      {#if sync.running === op}<span class="spinner" aria-hidden="true"></span>{/if}
      {sync.running === op ? RUNNING_LABEL[op] : labels[op]}
    </button>
  {/each}
  {#if sync.running}
    <button type="button" class="btn cancel" disabled={sync.cancelling} onclick={() => void sync.cancel()}>
      Cancel
    </button>
  {/if}
</div>

<style>
  .sync {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }
  .btn {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 7px 14px;
    color: var(--fg-0);
    white-space: nowrap;
  }
  .btn:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  /* One primary per screen (Commit, New branch): Push is primary-soft. Its label
     is fg-0, because volt-text on volt-soft over bg-1 stays under 4.5:1 in light. */
  .primary-soft {
    background: var(--volt-soft);
    border-color: var(--volt-line);
    color: var(--fg-0);
    font-weight: 600;
    padding: 7px 16px;
  }
  .primary-soft:hover:not(:disabled) {
    background: var(--volt-soft);
    border-color: var(--volt-text);
    filter: brightness(1.2);
  }
  .btn:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
    border-color: var(--line-2);
  }
  .btn.active:disabled {
    color: var(--fg-0);
  }
  .cancel {
    background: transparent;
    border-color: var(--line-2);
  }
  .spinner {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    border: 2px solid var(--line-2);
    border-top-color: var(--volt-text);
    flex: none;
  }
  @media (prefers-reduced-motion: no-preference) {
    .spinner {
      animation: spin 0.8s linear infinite;
    }
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
