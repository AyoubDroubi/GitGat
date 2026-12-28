<script lang="ts">
  import * as api from "../api";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";
  import Icon from "./Icon.svelte";

  let busy = $state(false);

  async function setUp() {
    if (busy) return;
    busy = true;
    const here = repo.here();
    try {
      await api.setUpLfs();
    } catch (e) {
      here.failed(e);
    }
    try {
      // Also after an error: LFS may be set up all the same, beside a hook that it left alone.
      if (here.isOpen()) await changes.refresh();
    } finally {
      busy = false;
    }
  }
</script>

{#if changes.view?.lfsMissing}
  <div class="banner warn" role="alert">
    <Icon name="alert" size={16} />
    <span class="text">Git LFS is not set up. Large files would go into git itself, for good.</span>
    <button type="button" class="action" disabled={busy} aria-busy={busy ? "true" : undefined} onclick={() => void setUp()}>
      Set it up
    </button>
  </div>
{/if}

<style>
  .banner {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin: 12px 12px 0;
    padding: 12px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    font-size: var(--fs-sm);
    line-height: 1.5;
    flex: none;
  }
  .banner :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .warn {
    border-color: color-mix(in srgb, var(--warn) 30%, transparent);
    background: var(--warn-soft);
    color: var(--fg-0);
  }
  .warn :global(svg) {
    color: var(--warn);
  }
  .text {
    flex: 1;
    min-width: 0;
  }
  .action {
    flex: none;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-weight: 600;
    white-space: nowrap;
  }
  .action:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .action:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
  }
</style>
