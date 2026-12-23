<script module lang="ts">
  import type { LockState } from "./LockBadge.svelte";

  export interface RowLock {
    state: LockState;
    owner?: string;
    age?: string;
  }
</script>

<script lang="ts">
  import { splitPath } from "../format";
  import type { Side } from "../types";
  import LockBadge from "./LockBadge.svelte";

  let {
    path,
    status,
    side,
    checked,
    selected,
    lock = null,
    disabledReason = null,
    renamedFrom = null,
    ontoggle,
    onselect,
  }: {
    path: string;
    /** Status letter: A M D R C T ? or U (conflict). */
    status: string;
    side: Side;
    checked: boolean;
    selected: boolean;
    lock?: RowLock | null;
    /** Set when staging is blocked; becomes the checkbox label. */
    disabledReason?: string | null;
    renamedFrom?: string | null;
    ontoggle: () => void;
    onselect: () => void;
  } = $props();

  const parts = $derived(splitPath(path));
  const tone = $derived(
    status === "A" || status === "?"
      ? status === "?"
        ? "untracked"
        : "added"
      : status === "D" || status === "U"
        ? "deleted"
        : "modified",
  );
  const statusName: Record<string, string> = {
    A: "added",
    M: "modified",
    D: "deleted",
    R: "renamed",
    C: "copied",
    T: "type changed",
    "?": "untracked",
    U: "conflicted",
  };
  const boxLabel = $derived(
    disabledReason ?? `${side === "staged" ? "Unstage" : "Stage"} ${parts.name}`,
  );

  function onkeydown(e: KeyboardEvent) {
    if (e.key === " " || e.key === "Spacebar") {
      e.preventDefault();
      if (!disabledReason) ontoggle();
    }
  }

  // Space activates buttons on keyup in some engines; it is ours already.
  function onkeyup(e: KeyboardEvent) {
    if (e.key === " " || e.key === "Spacebar") e.preventDefault();
  }
</script>

<div class={["row", selected && "selected"]} title={path}>
  <input
    type="checkbox"
    {checked}
    disabled={!!disabledReason}
    aria-label={boxLabel}
    tabindex="-1"
    onchange={(e) => {
      // The list re-renders from the backend's answer, not from the click.
      (e.currentTarget as HTMLInputElement).checked = checked;
      ontoggle();
    }}
  />
  <button
    type="button"
    class="main"
    data-row-button
    aria-current={selected ? "true" : undefined}
    onclick={onselect}
    {onkeydown}
    {onkeyup}
  >
    <span class={["letter", tone]} aria-hidden="true">{status}</span>
    <span class="sr-only">{statusName[status] ?? status}: </span>
    <span class="text">
      <bdi class="name" dir="ltr" data-name>{parts.name}</bdi>
      {#if parts.folder || renamedFrom}
        <span class="folder">
          {#if renamedFrom}<span class="sr-only">renamed from </span><bdi dir="ltr">{renamedFrom}</bdi> → {/if}<bdi dir="ltr"
            >{parts.folder}</bdi
          >
        </span>
      {/if}
    </span>
  </button>
  {#if lock}
    <LockBadge state={lock.state} owner={lock.owner} age={lock.age} />
  {/if}
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 44px;
    padding: 0 8px;
    border-radius: var(--radius-control);
  }
  .row:hover {
    background: var(--surface);
  }
  .row.selected {
    background: var(--row-selected);
    box-shadow: inset 0 0 0 1px var(--row-selected-line);
  }
  input[type="checkbox"] {
    flex: none;
    margin: 0;
    accent-color: var(--signal);
    cursor: pointer;
  }
  input[type="checkbox"]:disabled {
    cursor: not-allowed;
  }
  .main {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    text-align: left;
    border-radius: var(--radius-badge);
  }
  .main:focus-visible {
    outline-offset: 0;
  }
  .letter {
    width: 18px;
    flex: none;
    font-family: var(--font-mono);
    font-weight: 600;
  }
  .letter.modified {
    color: var(--modified);
  }
  .letter.added {
    color: var(--added);
  }
  .letter.deleted {
    color: var(--deleted);
  }
  .letter.untracked {
    color: var(--text-4);
  }
  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.35;
  }
  .name,
  .folder {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    text-align: start;
  }
  .name {
    font-weight: 500;
    color: var(--text);
  }
  .folder {
    color: var(--text-4);
    font-size: 11px;
    font-family: var(--font-mono);
  }
</style>
