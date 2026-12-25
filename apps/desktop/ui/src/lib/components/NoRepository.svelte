<script lang="ts">
  import type { Snippet } from "svelte";
  import { repo } from "../stores/repo.svelte";
  import EmptyState from "./EmptyState.svelte";
  import type { IconName } from "./Icon.svelte";

  let { icon, body, children }: { icon?: IconName; body: string; children?: Snippet } = $props();
</script>

<!-- What a screen shows without a repository, also while the last one opens. -->
{#if repo.opening || repo.starting}
  <EmptyState {icon} title="Opening your repository…" {children} />
{:else}
  <EmptyState
    {icon}
    title="No repository open"
    {body}
    actionLabel="Open repository"
    onaction={() => void repo.pickAndOpen()}
    {children}
  />
{/if}
