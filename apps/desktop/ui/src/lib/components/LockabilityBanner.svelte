<script lang="ts">
  import { lockabilityWarning } from "../format";
  import { repo } from "../stores/repo.svelte";
  import { sync } from "../stores/sync.svelte";
  import type { LockabilityState } from "../types";
  import Icon from "./Icon.svelte";

  let {
    lockability,
    page = false,
  }: {
    lockability: LockabilityState | undefined;
    /** Page margins (Locks) instead of list-pane margins (Changes). */
    page?: boolean;
  } = $props();

  const unavailable = $derived(lockability?.state === "unavailable" ? lockability : null);
  /**
   * No origin/HEAD (or no remote at all) is a set-up gap, not a fault:
   * informational, with a way to fix it.
   */
  const noDefault = $derived(unavailable?.kind === "no_default_branch");
  const hasRemote = $derived(!!repo.summary?.remote);
</script>

{#if unavailable && noDefault}
  <div class={["banner", "info", page && "page"]} role="status" aria-label="Protected-file rules">
    <Icon name="shield" size={16} />
    <span class="text">
      {#if hasRemote}
        Protected-file rules come from origin's default branch, which this clone doesn't know yet. Detect it to turn
        on lockable-file detection.
      {:else}
        This repository has no remote, so there is no default branch to read protected-file rules from.
      {/if}
    </span>
    {#if hasRemote}
      <button
        type="button"
        class="action"
        disabled={sync.detecting || !!sync.running}
        aria-busy={sync.detecting ? "true" : undefined}
        onclick={() => void sync.detectDefaultBranch()}
      >
        {sync.detecting ? "Detecting…" : "Detect default branch"}
      </button>
    {/if}
  </div>
{:else if unavailable}
  <div class={["banner", "warn", page && "page"]} role="alert">
    <Icon name="alert" size={16} />
    <span class="text">{lockabilityWarning(unavailable.message)}</span>
  </div>
{/if}

<style>
  .banner {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin: 12px 12px 0;
    padding: 12px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-panel);
    font-size: 12px;
    line-height: 1.5;
    flex: none;
  }
  .banner.page {
    gap: 12px;
    margin: 20px 28px 0;
    padding: 14px 16px;
  }
  .banner :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .warn {
    background: var(--lock-theirs-bg);
    color: var(--lock-theirs-text);
  }
  .info {
    background: var(--surface);
    color: var(--text-2);
    align-items: center;
  }
  .text {
    flex: 1;
    min-width: 0;
  }
  .action {
    flex: none;
    background: var(--surface-raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    padding: 6px 12px;
    color: var(--text);
    font-weight: 600;
    white-space: nowrap;
  }
  .action:hover:not(:disabled) {
    border-color: var(--signal);
  }
  .action:disabled {
    cursor: not-allowed;
    color: var(--text-4);
  }
</style>
