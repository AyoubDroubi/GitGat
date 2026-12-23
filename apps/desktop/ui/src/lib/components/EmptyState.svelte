<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";
  import type { IconName } from "./Icon.svelte";

  let {
    icon = "folder",
    title,
    body,
    actionLabel,
    onaction,
    busy = false,
    children,
  }: {
    icon?: IconName;
    title: string;
    body?: string;
    actionLabel?: string;
    onaction?: () => void;
    busy?: boolean;
    /** Extra content below the action (e.g. a recents list). */
    children?: Snippet;
  } = $props();
</script>

<div class="empty">
  <div class="tile" aria-hidden="true"><Icon name={icon} size={22} /></div>
  <h2>{title}</h2>
  {#if body}<p>{body}</p>{/if}
  {#if actionLabel && onaction}
    <button type="button" onclick={onaction} disabled={busy}>{actionLabel}</button>
  {/if}
  {@render children?.()}
</div>

<style>
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 48px 24px;
    text-align: center;
    height: 100%;
  }
  .tile {
    width: 52px;
    height: 52px;
    border-radius: var(--r-md);
    background: var(--bg-2);
    border: 1px solid var(--line-2);
    color: var(--volt-text);
    display: grid;
    place-items: center;
    margin-bottom: 8px;
  }
  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
    font-weight: 600;
  }
  p {
    margin: 0;
    max-width: 380px;
    color: var(--fg-2);
  }
  button {
    margin-top: 12px;
    background: var(--grad-volt) border-box;
    border: 0;
    border-radius: var(--r-sm);
    padding: 9px 16px;
    color: var(--volt-ink);
    font-weight: 700;
  }
  button:hover:not(:disabled) {
    filter: brightness(1.07);
  }
  button:disabled {
    opacity: 0.6;
  }
</style>
