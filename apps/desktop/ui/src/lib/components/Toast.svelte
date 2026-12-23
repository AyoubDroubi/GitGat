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
    background: var(--surface-raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    color: var(--text);
  }
  .toast.error {
    border-color: var(--danger-line);
  }
  .toast.success {
    border-color: var(--row-selected-line);
  }
  .icon {
    color: var(--deleted);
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
    border-radius: var(--radius-badge);
    background: transparent;
    color: var(--text-3);
  }
  .close:hover {
    background: var(--surface);
    color: var(--text);
  }
</style>
