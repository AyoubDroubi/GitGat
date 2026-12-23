<script lang="ts">
  import { historyDate } from "../format";
  import type { BranchView, RemoteBranchView } from "../types";
  import Icon from "./Icon.svelte";

  type Props = {
    index: number;
    /** First/last row of its panel (rounded corners). */
    first: boolean;
    last: boolean;
    /** Sync or a branch operation is running: actions are disabled. */
    disabled: boolean;
    /** Enter on the row: Switch (local) or Check out (remote). */
    onactivate: () => void;
  } & (
    | {
        kind: "local";
        branch: BranchView;
        onswitch: () => void;
        onpush: (setUpstream: boolean) => void;
        ondelete: () => void;
      }
    | { kind: "remote"; branch: RemoteBranchView; oncheckout: () => void }
  );

  let props: Props = $props();

  const local = $derived(props.kind === "local" ? props.branch : null);
  const remote = $derived(props.kind === "remote" ? props.branch : null);

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.ctrlKey && !e.altKey && !e.metaKey) {
      e.preventDefault();
      props.onactivate();
    }
  }
</script>

{#if local}
  <div
    class={["row", local.isHead && "current", props.first && "first", props.last && "last"]}
    data-branch={local.name}
  >
    <span class="icon" aria-hidden="true"><Icon name="branches" size={16} /></span>
    <button
      type="button"
      class="main"
      data-row-button
      data-index={props.index}
      aria-current={local.isHead ? "true" : undefined}
      {onkeydown}
    >
      <span class="name mono">
        <bdi>{local.name}</bdi>
        {#if local.isHead}<span class="current-label">Current</span>{/if}
      </span>
      <span class="meta">
        {#if local.gone}upstream gone{:else if local.upstream}tracks <bdi>{local.upstream}</bdi>{:else}no upstream{/if}{#if local.tipSummary}{" · "}<bdi>{local.tipSummary}</bdi
          >{:else if !local.upstream}{" · not published"}{/if}
      </span>
    </button>
    {#if local.ahead > 0}
      <span class="chip ahead" aria-label="{local.ahead} ahead" title="{local.ahead} commits to push">↑ {local.ahead}</span>
    {/if}
    {#if local.behind > 0}
      <span class="chip behind" aria-label="{local.behind} behind" title="{local.behind} commits to pull">↓ {local.behind}</span>
    {/if}
    <span class="actions">
      {#if local.gone && !local.isHead}
        <!-- Merged and deleted on the remote: deleting is the usual next step. -->
        <button
          type="button"
          class="btn primary"
          disabled={props.disabled}
          title="Delete {local.name} (only when fully merged)"
          onclick={() => props.kind === "local" && props.ondelete()}>Delete</button
        >
      {/if}
      {#if !local.upstream || local.gone}
        <button
          type="button"
          class={["btn", local.isHead && "primary"]}
          disabled={props.disabled}
          title="Push {local.name} to origin and track it"
          onclick={() => props.kind === "local" && props.onpush(true)}>Publish</button
        >
      {:else if local.ahead > 0}
        <button
          type="button"
          class={["btn", local.isHead && "primary"]}
          disabled={props.disabled}
          onclick={() => props.kind === "local" && props.onpush(false)}>Push</button
        >
      {/if}
      {#if !local.isHead}
        <button
          type="button"
          class="btn"
          disabled={props.disabled}
          onclick={() => props.kind === "local" && props.onswitch()}>Switch</button
        >
      {/if}
      {#if !local.isHead && !local.gone}
        <button
          type="button"
          class="btn quiet"
          disabled={props.disabled}
          title="Delete {local.name} (only when fully merged)"
          onclick={() => props.kind === "local" && props.ondelete()}>Delete</button
        >
      {/if}
    </span>
  </div>
{:else if remote}
  <div class={["row", "remote", props.first && "first", props.last && "last"]} data-branch={remote.name}>
    <button type="button" class="main" data-row-button data-index={props.index} {onkeydown}>
      <bdi class="name mono remote-name">{remote.name}</bdi>
      <span class="meta"><bdi>{remote.authorName}</bdi> · {historyDate(remote.time)}</span>
    </button>
    <span class="actions">
      <button
        type="button"
        class="btn"
        disabled={props.disabled}
        onclick={() => props.kind === "remote" && props.oncheckout()}>Check out</button
      >
    </span>
  </div>
{/if}

<style>
  .row {
    height: 44px;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 0 16px;
    border: 1px solid var(--line);
    border-top-width: 0;
    background: var(--panel);
    position: relative;
  }
  .row.first {
    border-top-width: 1px;
    border-top-left-radius: var(--radius-panel);
    border-top-right-radius: var(--radius-panel);
  }
  .row.last {
    border-bottom-left-radius: var(--radius-panel);
    border-bottom-right-radius: var(--radius-panel);
  }
  .row.current {
    background: var(--row-selected);
  }
  .row.current::before {
    content: "";
    position: absolute;
    inset: 0 auto 0 -1px;
    width: 2px;
    background: var(--signal);
  }
  .row.current.first::before {
    border-top-left-radius: var(--radius-panel);
  }
  .icon {
    display: flex;
    color: var(--text-3);
    flex: none;
  }
  .current .icon {
    color: var(--signal);
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 2px;
    background: transparent;
    border: 0;
    padding: 2px 4px;
    margin-left: -4px;
    border-radius: var(--radius-badge);
    color: var(--text);
    text-align: left;
  }
  .remote .main {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
  }
  .name {
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .remote-name {
    color: var(--text-2);
    font-weight: 400;
  }
  .current-label {
    margin-left: 6px;
    font-family: var(--font-ui);
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--signal-hover);
  }
  .meta {
    color: var(--text-3);
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .chip {
    flex: none;
    border-radius: var(--radius-badge);
    padding: 3px 8px;
    font-size: 11px;
    font-weight: 600;
  }
  .ahead {
    background: color-mix(in srgb, var(--signal) 14%, transparent);
    color: var(--signal-hover);
  }
  .behind {
    background: var(--stale-bg);
    color: var(--text-2);
  }
  .actions {
    display: flex;
    gap: 8px;
    flex: none;
  }
  .btn {
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    padding: 5px 12px;
    color: var(--text);
    font-size: 12px;
    white-space: nowrap;
  }
  .btn:hover:not(:disabled) {
    background: var(--surface-raised);
  }
  .primary {
    background: var(--primary);
    border-color: var(--primary);
    color: var(--on-signal);
    font-weight: 700;
  }
  .primary:hover:not(:disabled) {
    background: var(--primary-hover);
  }
  .quiet {
    background: transparent;
    border-color: var(--field-line);
  }
  .btn:disabled {
    cursor: not-allowed;
    color: var(--text-4);
    background: var(--surface);
    border-color: var(--line-strong);
  }
</style>
