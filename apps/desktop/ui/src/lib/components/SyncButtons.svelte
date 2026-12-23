<script lang="ts">
  import { branches } from "../stores/branches.svelte";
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
    !head
      ? "Detached HEAD: check out a branch to pull"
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
      class={["btn", op === "push" && "primary", sync.running === op && "active"]}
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
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    padding: 7px 14px;
    color: var(--text);
    white-space: nowrap;
  }
  .btn:hover:not(:disabled) {
    background: var(--surface-raised);
  }
  .primary {
    background: var(--primary);
    border-color: var(--primary);
    color: var(--on-signal);
    font-weight: 700;
    padding: 7px 16px;
  }
  .primary:hover:not(:disabled) {
    background: var(--primary-hover);
  }
  .btn:disabled {
    cursor: not-allowed;
    color: var(--text-4);
    background: var(--surface);
    border-color: var(--line-strong);
  }
  .btn.active:disabled {
    color: var(--text);
  }
  .cancel {
    background: transparent;
    border-color: var(--field-line);
  }
  .spinner {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    border: 2px solid var(--line-strong);
    border-top-color: var(--signal);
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
