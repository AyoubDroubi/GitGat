<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { onCompareClosed } from "../api";
  import { route } from "../route.svelte";
  import { compare, compareText } from "../stores/compare.svelte";
  import type { CompareTarget } from "../types";
  import Icon from "./Icon.svelte";

  /** Two versions of an asset, in Unreal Editor. */
  let { target }: { target: CompareTarget } = $props();

  const now = $derived(compare.state);
  const isProblem = $derived(now.s === "blocked" || now.s === "failed");
  const missesEngine = $derived(
    now.s === "blocked" && (now.kind === "engine_not_found" || now.kind === "custom_engine_not_found"),
  );
  const isOffered = $derived(
    now.s === "checking" || now.s === "ready" || (now.s === "blocked" && now.kind === "compare_running"),
  );

  $effect(() => {
    const shown = target;
    // It reads the state that it changes.
    untrack(() => compare.show(shown));
  });

  onMount(() => {
    const stopped = onCompareClosed(() => compare.closed());
    return () => {
      compare.show(null);
      void stopped.then((stop) => stop());
    };
  });
</script>

<div class={["says", isProblem && "problem"]} role="status">
  {#if isProblem}
    <span class={["icon", now.s === "failed" && "failed"]}><Icon name="alert" size={14} /></span>
  {/if}
  <span>{compareText(now)}</span>
</div>
{#if isOffered}
  <button type="button" disabled={now.s !== "ready"} onclick={() => void compare.start()}>Compare in Unreal Editor</button>
{:else if now.s === "downloading"}
  <button type="button" onclick={() => compare.cancel()}>Cancel</button>
{:else if now.s === "opening"}
  <button type="button" disabled>Opening…</button>
{:else if missesEngine}
  <button type="button" onclick={() => route.go("settings")}>Open Settings</button>
{:else if now.s === "failed" && now.canRetry}
  <button type="button" onclick={() => compare.retry()}>Try again</button>
{/if}

<style>
  .says {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin-top: 4px;
    font-size: var(--fs-sm);
    color: var(--fg-2);
  }
  .problem {
    color: var(--fg-0);
  }
  .icon {
    display: flex;
    flex: none;
    padding-top: 2px;
    color: var(--warn);
  }
  .icon.failed {
    color: var(--err);
  }
  button {
    align-self: flex-start;
    margin-top: 8px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  button:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  button:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
</style>
