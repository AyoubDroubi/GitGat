<script lang="ts">
  import { historyDate } from "../format";
  import type { BranchView, RemoteBranchView, Tag } from "../types";
  import Icon from "./Icon.svelte";

  type Props = {
    index: number;
    /** First/last row of its panel (rounded corners). */
    first: boolean;
    last: boolean;
    /** Why the actions are off (a sync or a branch operation runs); null when they are not. */
    blocked: string | null;
    /** The same for Switch and Check out, which also change the folder. */
    switchBlocked: string | null;
    selected: boolean;
    /** The switch to this branch is running. */
    switching: boolean;
    onselect: () => void;
    /** Enter or a double click on the row: Switch (local), Check out (remote) or Show in History (tag). */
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
    | { kind: "tag"; branch: Tag }
  );

  let props: Props = $props();

  const local = $derived(props.kind === "local" ? props.branch : null);
  const remote = $derived(props.kind === "remote" ? props.branch : null);

  const tag = $derived(props.kind === "tag" ? props.branch : null);

  /** The second line is cut in a narrow window. */
  const localMeta = $derived(
    local
      ? (local.gone ? "upstream gone" : local.upstream ? `tracks ${local.upstream}` : "no upstream") +
          (local.tipSummary ? ` · ${local.tipSummary}` : local.upstream ? "" : " · not published")
      : undefined,
  );

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.ctrlKey && !e.altKey && !e.metaKey) {
      e.preventDefault();
      props.onactivate();
    }
  }
</script>

{#if local}
  <div
    class={["row", local.isHead && "current", props.selected && "selected", props.first && "first", props.last && "last"]}
    data-branch={local.name}
  >
    <span class="icon" aria-hidden="true"><Icon name="branches" size={16} /></span>
    <button
      type="button"
      class="main"
      data-row-button
      data-index={props.index}
      aria-current={local.isHead ? "true" : undefined}
      onclick={props.onselect}
      ondblclick={props.onactivate}
      {onkeydown}
    >
      <span class="name mono" title={local.name}>
        <bdi>{local.name}</bdi>
        {#if local.isHead}<span class="current-label">Current</span>{/if}
      </span>
      <span class="meta" title={localMeta}>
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
          class="btn primary-soft"
          disabled={props.blocked !== null}
          title={props.blocked ?? `Delete ${local.name} (only when fully merged)`}
          onclick={() => props.kind === "local" && props.ondelete()}>Delete…</button
        >
      {/if}
      {#if !local.upstream || local.gone}
        <button
          type="button"
          class={["btn", local.isHead && "primary-soft"]}
          disabled={props.blocked !== null}
          title={props.blocked ?? `Push ${local.name} to origin and track it`}
          onclick={() => props.kind === "local" && props.onpush(true)}>Publish</button
        >
      {:else if local.ahead > 0}
        <button
          type="button"
          class={["btn", local.isHead && "primary-soft"]}
          disabled={props.blocked !== null}
          title={props.blocked ?? undefined}
          onclick={() => props.kind === "local" && props.onpush(false)}>Push</button
        >
      {/if}
      {#if !local.isHead}
        <button
          type="button"
          class="btn"
          disabled={props.switchBlocked !== null}
          title={props.switchBlocked ?? undefined}
          onclick={() => props.kind === "local" && props.onswitch()}>{props.switching ? "Switching…" : "Switch"}</button
        >
      {/if}
      {#if !local.isHead && !local.gone}
        <button
          type="button"
          class="btn quiet"
          disabled={props.blocked !== null}
          title={props.blocked ?? `Delete ${local.name} (only when fully merged)`}
          onclick={() => props.kind === "local" && props.ondelete()}>Delete…</button
        >
      {/if}
    </span>
  </div>
{:else if remote}
  <div class={["row", "remote", props.selected && "selected", props.first && "first", props.last && "last"]} data-branch={remote.name}>
    <button type="button" class="main" data-row-button data-index={props.index} onclick={props.onselect} ondblclick={props.onactivate} {onkeydown}>
      <bdi class="name mono remote-name" title={remote.name}>{remote.name}</bdi>
      <span class="meta" title={`${remote.authorName} · ${historyDate(remote.time)}`}><bdi>{remote.authorName}</bdi> · {historyDate(remote.time)}</span>
    </button>
    <span class="actions">
      <button
        type="button"
        class="btn"
        disabled={props.switchBlocked !== null}
        title={props.switchBlocked ?? undefined}
        onclick={() => props.kind === "remote" && props.oncheckout()}>{props.switching ? "Switching…" : "Check out"}</button
      >
    </span>
  </div>
{:else if tag}
  <div class={["row", "remote", props.selected && "selected", props.first && "first", props.last && "last"]} data-tag={tag.name}>
    <button type="button" class="main" data-row-button data-index={props.index} onclick={props.onselect} ondblclick={props.onactivate} {onkeydown}>
      <bdi class="name mono remote-name" title={tag.name}>{tag.name}</bdi>
      <span class="meta" title={`${tag.summary} · ${historyDate(tag.time)}`}><bdi>{tag.summary}</bdi> · {historyDate(tag.time)}</span>
    </button>
    <span class="actions">
      <button type="button" class="btn" onclick={props.onactivate}>Show in History</button>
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
    background: var(--bg-0);
    position: relative;
  }
  .row.selected {
    background: var(--bg-3);
  }
  .row.first {
    border-top-width: 1px;
    border-top-left-radius: var(--r-md);
    border-top-right-radius: var(--r-md);
  }
  .row.last {
    border-bottom-left-radius: var(--r-md);
    border-bottom-right-radius: var(--r-md);
  }
  .row.current {
    background: var(--volt-soft);
  }
  .row.current::before {
    content: "";
    position: absolute;
    inset: 0 auto 0 -1px;
    width: 2px;
    background: var(--grad-volt) border-box;
  }
  .row.current.first::before {
    border-top-left-radius: var(--r-md);
  }
  .icon {
    display: flex;
    color: var(--fg-2);
    flex: none;
  }
  .current .icon {
    color: var(--volt-text);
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
    border-radius: var(--r-xs);
    color: var(--fg-0);
    text-align: left;
    line-height: 1.3;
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
    color: var(--fg-1);
    font-weight: 400;
  }
  .current-label {
    margin-left: 6px;
    font-family: var(--font-ui);
    font-size: var(--fs-xs);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--volt-text);
  }
  .meta {
    color: var(--fg-2);
    font-size: var(--fs-sm);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* fg-2 has only 4.21:1 on bg-3 in light. */
  .row.selected .meta {
    color: var(--fg-1);
  }
  .chip {
    flex: none;
    border-radius: var(--r-xs);
    padding: 3px 8px;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    font-weight: 600;
  }
  .ahead {
    background: var(--bg-3);
    color: var(--fg-1);
  }
  .behind {
    background: var(--bg-3);
    color: var(--fg-1);
  }
  .actions {
    display: flex;
    gap: 8px;
    flex: none;
  }
  .btn {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 5px 12px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  .btn:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  /* One primary per screen (New branch): row actions are primary-soft, label in fg-0 for 4.5:1 in light. */
  .primary-soft {
    background: var(--volt-soft);
    border-color: var(--volt-line);
    color: var(--fg-0);
    font-weight: 600;
  }
  .primary-soft:hover:not(:disabled) {
    background: var(--volt-soft);
    border-color: var(--volt-text);
    filter: brightness(1.2);
  }
  .quiet {
    background: transparent;
    border-color: var(--line-2);
  }
  .btn:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
    border-color: var(--line-2);
  }
</style>
