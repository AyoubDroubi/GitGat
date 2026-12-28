<script lang="ts">
  import * as api from "../api";
  import { firstClick } from "../clicks";
  import { exactTime, formatBytes, historyDate } from "../format";
  import { friendlyMessage } from "../messages";
  import { changes } from "../stores/changes.svelte";
  import type { FileVersion, MergeVersions } from "../types";
  import Icon from "./Icon.svelte";

  let {
    path,
    asset,
    mine,
    theirs,
  }: {
    path: string;
    /** It can't be joined line by line. */
    asset: boolean;
    /** Names of the two sides. */
    mine: string;
    theirs: string;
  } = $props();

  let versions = $state<MergeVersions | null>(null);
  let error = $state<string | null>(null);

  $effect(() => {
    const of = path;
    versions = null;
    error = null;
    let current = true;
    api.mergeVersions(of).then(
      (v) => current && (versions = v),
      (e) => current && (error = friendlyMessage(api.toApiError(e))),
    );
    return () => (current = false);
  });

  const deleted = $derived(versions !== null && (versions.mine.size === null || versions.theirs.size === null));
  const isMap = $derived(/\.umap$/i.test(path));
  const label = (v: FileVersion, name: string) =>
    !deleted ? `Keep ${name}` : v.size === null ? "Delete the file" : "Keep the file";
</script>

{#snippet side(which: "mine" | "theirs", v: FileVersion, name: string)}
  <div class="version">
    <strong><bdi dir="ltr">{name}</bdi></strong>
    <span title={v.time ? exactTime(v.time) : undefined}>
      {#if which === "mine"}You{:else}<bdi>{v.authorName || "Unknown"}</bdi>{/if}{#if v.time}
        · {historyDate(v.time)}{/if}
    </span>
    <span>{v.size === null ? "Deleted" : formatBytes(v.size)}</span>
    <button
      type="button"
      class="version-keep"
      disabled={changes.busy || changes.gitLocked}
      onclick={firstClick(() => void changes.takeVersion(path, which))}>{label(v, name)}</button
    >
  </div>
{/snippet}

<div class="conflict" tabindex="-1" data-focus-target>
  <Icon name="alert" size={20} />
  <div class="conflict-body">
    {#if deleted && versions}
      <strong>Keep this file or delete it?</strong>
      <p>
        {#if versions.mine.size === null}
          You deleted it. <bdi>{versions.theirs.authorName || "Somebody"}</bdi> changed it on <bdi dir="ltr">{theirs}</bdi>.
        {:else}
          You changed it. <bdi>{versions.theirs.authorName || "Somebody"}</bdi> deleted it on <bdi dir="ltr">{theirs}</bdi>.
        {/if}
      </p>
    {:else if asset}
      <strong>Choose the version that stays</strong>
      <p>
        Both sides changed this {isMap ? "map" : "asset"}. It can't be joined line by line, so one of the two stays.
      </p>
    {:else}
      <strong>This file has a conflict</strong>
      <p>
        Take one version as it is, or open the file, choose what stays in each place, save it and mark it as resolved.
      </p>
    {/if}
    {#if versions}
      <div class="versions">
        {@render side("mine", versions.mine, mine)}
        {@render side("theirs", versions.theirs, theirs)}
      </div>
      <p class="fine">You can change your choice until you finish the merge.</p>
    {:else if error}
      <p role="alert">{error}</p>
    {:else}
      <p>Reading both versions…</p>
    {/if}
  </div>
</div>

<style>
  .conflict {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    max-width: 640px;
    margin: 20px;
    padding: 16px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    background: var(--bg-1);
  }
  .conflict > :global(svg) {
    flex: none;
    color: var(--warn);
  }
  .conflict-body {
    flex: 1;
    min-width: 0;
  }
  p {
    margin: 4px 0 14px;
    color: var(--fg-1);
    line-height: 1.5;
  }
  .fine {
    margin-bottom: 0;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .versions {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 12px;
    margin-bottom: 14px;
  }
  .version {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    padding: 14px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    background: var(--bg-2);
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .version strong {
    color: var(--fg-0);
    font-family: var(--font-mono);
    overflow-wrap: anywhere;
  }
  .version-keep {
    margin-top: 10px;
    padding: 6px 12px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    background: var(--bg-3);
    color: var(--fg-0);
    font-size: var(--fs-sm);
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .version-keep:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .version-keep:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
</style>
