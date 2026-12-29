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
  import { elsewhereHint, elsewhereText } from "../stores/elsewhere.svelte";
  import type { Elsewhere, Side } from "../types";
  import LockBadge from "./LockBadge.svelte";

  let {
    path,
    status,
    side,
    checked,
    selected,
    many = false,
    lock = null,
    changed = null,
    disabledReason = null,
    renamedFrom = null,
    mark = null,
    depth = 0,
    ontoggle,
    onselect,
  }: {
    path: string;
    /** Status letter: A M D R C T ? or U (conflict). */
    status: string;
    side: Side;
    checked: boolean;
    selected: boolean;
    /** Several files are selected: then Space is about all of them. */
    many?: boolean;
    lock?: RowLock | null;
    /** Somebody changed it on another branch. */
    changed?: Elsewhere | null;
    /** Set when staging is blocked; becomes the checkbox label. */
    disabledReason?: string | null;
    renamedFrom?: string | null;
    /** A warning about the file, shown before its folder. */
    mark?: string | null;
    /** Below a folder row, which names the folder. */
    depth?: 0 | 1 | 2;
    /** `bySpace`: the key, not the box or a double click. */
    ontoggle: (bySpace?: boolean) => void;
    onselect: (e: MouseEvent) => void;
  } = $props();

  const parts = $derived(splitPath(path));
  const folder = $derived(depth > 0 && !renamedFrom ? "" : parts.folder);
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
    disabledReason ??
      (status === "U" ? `Mark ${parts.name} as resolved` : `${side === "staged" ? "Unstage" : "Stage"} ${parts.name}`),
  );

  function onkeydown(e: KeyboardEvent) {
    if (e.key === " " || e.key === "Spacebar") {
      e.preventDefault();
      // Held down it would go on to files that nobody looked at.
      if ((!disabledReason || (many && selected)) && !e.repeat) ontoggle(true);
    }
  }

  // Space activates buttons on keyup in some engines; it is ours already.
  function onkeyup(e: KeyboardEvent) {
    if (e.key === " " || e.key === "Spacebar") e.preventDefault();
  }
</script>

<div class={["row", selected && "selected", depth === 1 && "deep", depth === 2 && "deeper"]} title={path}>
  <input
    type="checkbox"
    {checked}
    disabled={!!disabledReason}
    aria-label={boxLabel}
    tabindex="-1"
    onclick={(e) => {
      // By the second click of a double click the next file may be here.
      if (e.detail > 1) e.preventDefault();
    }}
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
    aria-current={selected && !many ? "true" : undefined}
    aria-pressed={many ? selected : undefined}
    onclick={onselect}
    ondblclick={(e) => !disabledReason && !e.ctrlKey && !e.shiftKey && ontoggle()}
    {onkeydown}
    {onkeyup}
  >
    <span class={["letter", tone]} aria-hidden="true">{status}</span>
    <span class="sr-only">{statusName[status] ?? status}: </span>
    <span class="text">
      <bdi class="name" dir="ltr" data-name>{parts.name}</bdi>
      {#if folder || renamedFrom || mark}
        <span class="folder">
          {#if mark}<span class="mark">{mark}</span>{#if folder || renamedFrom}{" · "}{/if}{/if}{#if renamedFrom}<span class="sr-only">renamed from </span><bdi dir="ltr">{renamedFrom}</bdi> → {/if}<bdi dir="ltr"
            >{folder}</bdi
          >
        </span>
      {/if}
    </span>
  </button>
  {#if changed && (!lock || lock.state === "lockable")}
    <span class="newer" title={elsewhereHint(changed)}>{elsewhereText(changed)}<span class="sr-only">, {elsewhereHint(changed)}</span></span>
  {:else if lock}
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
    border-radius: var(--r-sm);
  }
  .row.deep {
    padding-inline-start: 28px;
  }
  .row.deeper {
    padding-inline-start: 56px;
  }
  .row:hover {
    background: var(--hover-soft);
  }
  .row.selected {
    background: var(--volt-soft);
    box-shadow: inset 0 0 0 1px var(--volt-line);
  }
  .newer {
    flex: none;
    max-width: 45%;
    overflow: hidden;
    padding: 2px 8px;
    border: 1px solid color-mix(in srgb, var(--warn) 40%, transparent);
    border-radius: var(--r-pill);
    background: var(--warn-soft);
    color: var(--warn-text);
    font-size: var(--fs-xs);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  input[type="checkbox"] {
    flex: none;
    margin: 0;
    accent-color: var(--volt);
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
    border-radius: var(--r-xs);
  }
  .main:focus-visible {
    outline-offset: 0;
  }
  .letter {
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    border: 1px solid currentColor;
    border-radius: var(--r-xs);
    flex: none;
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 700;
  }
  .letter.modified {
    color: var(--status-modified);
  }
  .letter.added {
    color: var(--status-added);
  }
  .letter.deleted {
    color: var(--status-deleted);
  }
  .letter.untracked {
    color: var(--status-untracked);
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
    color: var(--fg-0);
  }
  .mark {
    color: var(--warn-text);
    font-family: var(--font-ui);
    font-weight: 600;
  }
  .folder {
    color: var(--fg-2);
    font-size: var(--fs-xs);
    font-family: var(--font-mono);
  }
</style>
