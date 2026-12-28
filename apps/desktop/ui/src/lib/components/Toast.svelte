<script lang="ts">
  import { firstClick } from "../clicks";
  import { messageParts } from "../messages";
  import { route } from "../route.svelte";
  import { toasts } from "../stores/toast.svelte";
  import type { ToastItem } from "../stores/toast.svelte";
  import Icon from "./Icon.svelte";
</script>

{#snippet toast(t: ToastItem)}
    <!-- `order`: the two groups below look like one list, the newest message lowest. -->
    <div
      class={["toast", t.tone]}
      style:order={t.id}
      role={t.tone === "error" ? "alert" : undefined}
      onpointerenter={() => toasts.hold(t.id, "pointer")}
      onpointerleave={() => toasts.release(t.id, "pointer")}
      onfocusin={() => toasts.hold(t.id, "focus")}
      onfocusout={() => toasts.release(t.id, "focus")}
    >
      {#if t.tone === "error"}<span class="icon"><Icon name="alert" size={14} /></span>{/if}
      <div class="msg">
        {#if t.tone === "error"}
          <span class="sr-only">Error: </span>
          {#each messageParts(t.message) as part, i (i)}
            {#if part.t === "text"}{part.text}{:else if part.t === "name"}<bdi class="mono">{part.name}</bdi>{:else}
              <ul>
                {#each part.names as name (name)}<li><bdi class="mono" dir="ltr">{name}</bdi></li>{/each}
                {#if part.more > 0}<li class="more">and {part.more} more</li>{/if}
              </ul>
            {/if}
          {/each}
        {:else}{t.message}{/if}
        {#if t.toChanges && route.current !== "changes"}
          <button type="button" class="action" onclick={() => route.go("changes")}>Open Changes</button>
        {/if}
        {#if t.action}
          <button type="button" class="action" onclick={firstClick(t.action.run)}>{t.action.label}</button>
        {/if}
      </div>
      <button type="button" class="close" aria-label="Close" onclick={firstClick(() => toasts.dismiss(t.id))}>
        <Icon name="close" size={12} />
      </button>
    </div>
{/snippet}

<!-- An error is announced at once, the rest when there is a pause. Never one inside the other: it would be read twice. -->
<div class="stack">
  <div class="group" aria-live="polite" aria-atomic="false">
    {#each toasts.items.filter((t) => t.tone !== "error") as t (t.id)}{@render toast(t)}{/each}
  </div>
  <div class="group">
    {#each toasts.items.filter((t) => t.tone === "error") as t (t.id)}{@render toast(t)}{/each}
  </div>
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
  .group {
    display: contents;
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
    min-width: 0;
    overflow-wrap: anywhere;
    max-height: 60vh;
    overflow-y: auto;
  }
  .msg .mono {
    font-size: var(--fs-sm);
  }
  ul {
    list-style: none;
    margin: 6px 0;
    padding: 6px 8px;
    /* Only the list scrolls: what to do next, below it, stays in view. */
    max-height: 176px;
    overflow-y: auto;
    background: var(--bg-0);
    border-radius: var(--r-xs);
  }
  li + li {
    margin-top: 4px;
  }
  .more {
    color: var(--fg-2);
  }
  .action {
    display: block;
    margin-top: 8px;
    padding: 5px 12px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  .action:hover {
    background: var(--bg-4);
    border-color: var(--line-3);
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
