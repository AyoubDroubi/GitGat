<script lang="ts">
  import { toasts } from "../stores/toast.svelte";
  import type { HistoryRow } from "../types";
  import Icon from "./Icon.svelte";
  import RefChip from "./RefChip.svelte";

  let {
    row,
    onparent,
  }: {
    row: HistoryRow;
    /** Selects a parent commit when it is loaded; false when it is not. */
    onparent?: (id: string) => boolean;
  } = $props();

  let title: HTMLHeadingElement | undefined = $state();
  let copied = $state(false);

  const initials = $derived(
    row.authorName
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((w) => w[0]?.toUpperCase() ?? "")
      .join("") || "?",
  );
  const when = $derived(formatWhen(row.time));

  function formatWhen(unix: number): string {
    const d = new Date(unix * 1000);
    const date = d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
    const time = d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", hour12: false });
    return `${date} · ${time}`;
  }

  /** Moves keyboard focus into the pane (Enter on a history row). */
  export function focus(): void {
    title?.focus();
  }

  async function copy() {
    try {
      await navigator.clipboard.writeText(row.id);
      copied = true;
      setTimeout(() => (copied = false), 1500);
      toasts.success("Commit hash copied");
    } catch {
      toasts.error({ message: "Could not copy to the clipboard" });
    }
  }
</script>

<div class="head">
  <span class="label">{row.parents.length > 1 ? "Merge commit" : "Commit"}</span>
  <h2 id="commit-details-title" tabindex="-1" bind:this={title}>{row.summary}</h2>
  <div class="author">
    <span class="avatar" aria-hidden="true">{initials}</span>
    <span class="who">
      <bdi class="name">{row.authorName}</bdi>
      <span class="when">{when}</span>
    </span>
  </div>
  <div class="hash">
    <code class="full">{row.id}</code>
    <button type="button" class="icon-btn" aria-label="Copy full commit hash" title="Copy" onclick={() => void copy()}>
      <Icon name={copied ? "check" : "copy"} size={14} />
    </button>
  </div>
  <div class="parents">
    <span class="muted">{row.parents.length === 0 ? "Root commit · no parents" : row.parents.length === 1 ? "Parent" : "Parents"}</span>
    {#each row.parents as p (p)}
      <button
        type="button"
        class="parent mono"
        title="Show {p.slice(0, 7)}"
        onclick={() => {
          if (onparent && !onparent(p)) toasts.info("That commit is further down; scroll to load it");
        }}>{p.slice(0, 7)}</button
      >
    {/each}
  </div>
  {#if row.refs.length > 0}
    <div class="refs">
      {#each row.refs as r (r.kind + r.name)}<RefChip label={r} />{/each}
    </div>
  {/if}
</div>

<div class="files">
  <span class="label">Files</span>
  <p class="note">
    Changed files are not available yet: this version of Barrage Gate can't list the files of a commit.
  </p>
</div>

<style>
  .head {
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    border-bottom: 1px solid var(--line);
  }
  .label {
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-4);
  }
  h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    line-height: 1.4;
    overflow-wrap: anywhere;
  }
  .author {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .avatar {
    width: 28px;
    height: 28px;
    border-radius: 50%;
    background: var(--repo-tile);
    color: var(--lock-mine-text);
    display: grid;
    place-items: center;
    font-size: 11px;
    font-weight: 700;
    flex: none;
  }
  .who {
    display: flex;
    flex-direction: column;
  }
  .name {
    font-weight: 500;
  }
  .when,
  .muted {
    color: var(--text-3);
    font-size: 12px;
  }
  .hash {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .full {
    font-size: 12px;
    color: var(--text-2);
    overflow-wrap: anywhere;
    min-width: 0;
  }
  .icon-btn {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    color: var(--text-2);
  }
  .icon-btn:hover {
    color: var(--text);
    background: var(--surface-raised);
  }
  .parents,
  .refs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .parent {
    background: transparent;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-badge);
    padding: 1px 6px;
    font-size: 12px;
    color: var(--text-2);
  }
  .parent:hover {
    color: var(--text);
    border-color: var(--field-line);
  }
  .files {
    padding: 14px 20px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .note {
    margin: 0;
    color: var(--text-3);
    font-size: 12px;
    line-height: 1.5;
  }
</style>
