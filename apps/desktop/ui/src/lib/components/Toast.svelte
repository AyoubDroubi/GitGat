<script lang="ts">
  import { toasts } from "../stores/toast.svelte";
  import Icon from "./Icon.svelte";
</script>

<!-- One polite live region announces every toast; no nested alert roles. -->
<div class="stack" aria-live="polite" aria-atomic="false">
  {#each toasts.items as t (t.id)}
    <div class={["toast", t.tone]}>
      {#if t.tone === "error"}<span class="icon"><Icon name="alert" size={14} /></span>{/if}
      <span class="msg">{#if t.tone === "error"}<span class="sr-only">Error: </span>{/if}{t.message}</span>
      <button type="button" class="close" aria-label="Dismiss" onclick={() => toasts.dismiss(t.id)}>
        <Icon name="close" size={12} />
      </button>
    </div>
  {/each}
</div>

<style>
  .stack {
    position: fixed;
    right: 20px;
    bottom: 20px;
    z-index: 50;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: 420px;
    pointer-events: none;
  }
  .toast {
    pointer-events: auto;
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 10px 10px 12px;
    background: var(--bg-2);
    border: 1px solid var(--line-3);
    border-radius: var(--r-md);
    box-shadow: var(--shadow-pop);
    color: var(--fg-0);
  }
  .toast.error {
    border-color: color-mix(in srgb, var(--err) 55%, transparent);
  }
  .toast.success {
    border-color: color-mix(in srgb, var(--ok) 45%, transparent);
  }
  .icon {
    color: var(--err);
    display: flex;
    padding-top: 2px;
  }
  .msg {
    flex: 1;
    overflow-wrap: anywhere;
  }
  .close {
    flex: none;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border: 0;
    border-radius: var(--r-xs);
    background: transparent;
    color: var(--fg-2);
  }
  .close:hover {
    background: var(--hover-soft);
    color: var(--fg-0);
  }
</style>
