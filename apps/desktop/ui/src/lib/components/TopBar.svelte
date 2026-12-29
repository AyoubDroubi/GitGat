<script module lang="ts">
  class Shown {
    open = $state(false);
  }
  /** The list under the branch button. */
  export const branchList = new Shown();
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import { shortId } from "../format";
  import { branches } from "../stores/branches.svelte";
  import { repo } from "../stores/repo.svelte";
  import BranchList from "./BranchList.svelte";
  import Icon from "./Icon.svelte";
  import SyncButtons from "./SyncButtons.svelte";

  let {
    title,
    children,
  }: {
    /** Screen name shown before the branch pill (15 px heading). */
    title?: string;
    /** Screen tools (filter, search) between the status and the sync buttons. */
    children?: Snippet;
  } = $props();

  let button: HTMLButtonElement | undefined = $state();

  // Another screen has another bar.
  $effect(() => () => {
    branchList.open = false;
  });

  function close(back: boolean) {
    branchList.open = false;
    if (back) button?.focus();
  }

  const detachedAt = $derived(repo.summary?.detachedAt ?? null);
  const upstreamRemote = $derived(repo.head?.upstream?.split("/")[0] ?? null);
  /** Null for a branch that has nothing to count against. */
  const counts = $derived(
    repo.head && upstreamRemote && !repo.head.gone
      ? {
          ahead: repo.head.ahead,
          behind: repo.head.behind,
          words: `${repo.head.ahead} ahead · ${repo.head.behind} behind ${upstreamRemote}`,
        }
      : null,
  );

  let words: HTMLElement | undefined = $state();
  /** The words do not fit: signs stand in their place. */
  let tight = $state(false);
  $effect(() => {
    void counts?.words;
    const el = words;
    if (!el) return;
    // What does not fit goes to a second line, which is cut off.
    const look = () => (tight = el.scrollHeight > el.clientHeight * 1.5);
    look();
    if (typeof ResizeObserver === "undefined") return;
    const seen = new ResizeObserver(look);
    seen.observe(el);
    return () => seen.disconnect();
  });
</script>

<header class="topbar">
  {#if title}<h1>{title}</h1>{/if}
  <button
    bind:this={button}
    type="button"
    class="branch"
    title={detachedAt ? `Detached HEAD at ${detachedAt}` : (repo.summary?.branch ?? "Unknown branch")}
    aria-haspopup="listbox"
    aria-expanded={branchList.open}
    onclick={() => (branchList.open = !branchList.open)}
  >
    <span class="branch-icon"><Icon name="branches" size={14} /></span>
    {#if detachedAt}
      <span class="none">No branch · <bdi class="mono">{shortId(detachedAt)}</bdi></span>
    {:else}
      <bdi class="mono">{repo.summary?.branch ?? "Unknown branch"}</bdi>
    {/if}
    <Icon name="caret-down" size={12} />
  </button>
  {#if branchList.open && button}<BranchList anchor={button} onclose={close} />{/if}
  {#if branches.switching}
    <span class="status switching" role="status">
      <span class="spinner" aria-hidden="true"></span>
      Switching to <bdi class="mono">{branches.switching}</bdi>…
    </span>
  {:else if counts}
    <span
      class={["status", "counts", counts.ahead > 0 && counts.behind > 0 && "both", tight && "tight"]}
      title={`${counts.words}, as of the last fetch`}
    >
      <span class="words" bind:this={words}>{counts.words}</span>
      <span class="short" aria-hidden="true">
        {#if counts.ahead > 0}<span>↑{counts.ahead}</span>{/if}
        {#if counts.behind > 0}<span class="behind">↓{counts.behind}</span>{/if}
      </span>
    </span>
  {:else if repo.head}
    <span class="status">{repo.head.gone ? "Upstream gone" : "Not published"}</span>
  {/if}
  <div class="grow"></div>
  {@render children?.()}
  <SyncButtons />
</header>

<style>
  .topbar {
    height: 56px;
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 20px;
    border-bottom: 1px solid var(--line);
    background: var(--bg-1);
    min-width: 0;
  }
  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
    font-weight: 700;
  }
  .branch {
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 7px 12px;
    color: var(--fg-0);
    font-weight: 600;
    min-width: 120px;
  }
  .branch .mono {
    font-size: var(--fs-sm);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .none {
    white-space: nowrap;
  }
  .branch-icon {
    display: flex;
    color: var(--volt-text);
  }
  /* Both sides have new commits: a plain pull or push does not get through. */
  .status.both {
    color: var(--warn-text);
  }
  .status {
    color: var(--fg-2);
    font-size: var(--fs-sm);
    white-space: nowrap;
    /* Gives way before the branch and the tools do. */
    flex: 0 1000 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* Both forms lie on one another: the signs keep their width, the words take what is left. */
  .status.counts {
    display: grid;
    min-width: auto;
    overflow: visible;
  }
  .words,
  .short {
    grid-area: 1 / 1;
  }
  /* May break anywhere: a single line would never get narrower than its text. */
  .words {
    height: 1lh;
    overflow: hidden;
    overflow-wrap: anywhere;
    white-space: normal;
  }
  .short {
    display: flex;
    gap: 6px;
    color: var(--fg-2);
  }
  .behind {
    color: var(--warn-text);
  }
  /* Not hidden from a screen reader. */
  .tight .words,
  .counts:not(.tight) .short {
    opacity: 0;
  }
  .switching {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--fg-1);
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
  .grow {
    flex: 1;
  }
</style>
