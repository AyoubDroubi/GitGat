<script lang="ts">
  import type { RefLabel } from "../types";

  let { label }: { label: RefLabel } = $props();

  const titles = { head: "Checked-out branch", local: "Local branch", remote: "Remote branch", tag: "Tag" } as const;
</script>

<!-- Kind is in the title too: colour alone never carries meaning. -->
<bdi class={["chip", label.kind]} title="{titles[label.kind]}: {label.name}">{label.name}</bdi>

<style>
  /* Gate RefChip: head = volt, local = lock-mine tint, remote neutral, tag outlined. */
  .chip {
    display: inline-block;
    flex: none;
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    border: 1px solid transparent;
    border-radius: var(--r-xs);
    padding: 1px 7px;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    line-height: 1.4;
    background: var(--ref-remote-soft);
    color: var(--ref-remote-text);
  }
  .head {
    background: var(--ref-head-soft);
    border-color: var(--volt-line);
    color: var(--ref-head-text);
    font-weight: 600;
  }
  .local {
    background: var(--ref-local-soft);
    color: var(--ref-local-text);
    font-weight: 600;
  }
  .tag {
    background: var(--ref-tag-soft);
    border-color: var(--ref-tag-line);
  }
</style>
