<script lang="ts">
  import type { RefLabel } from "../types";

  let { label }: { label: RefLabel } = $props();

  const titles = { head: "Checked-out branch", local: "Local branch", remote: "Remote branch", tag: "Tag" } as const;
</script>

<!-- Kind is in the title too: colour alone never carries meaning. -->
<bdi class={["chip", label.kind]} title="{titles[label.kind]}: {label.name}">{label.name}</bdi>

<style>
  .chip {
    display: inline-block;
    flex: none;
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    border-radius: var(--radius-badge);
    padding: 2px 8px;
    font-family: var(--font-mono);
    font-size: 11px;
    line-height: 1.4;
    background: var(--stale-bg);
    color: var(--text-2);
  }
  .head {
    background: color-mix(in srgb, var(--signal) 16%, transparent);
    color: var(--signal-hover);
    font-weight: 600;
  }
  .local {
    background: var(--lock-mine-bg);
    color: var(--lock-mine-text);
    font-weight: 600;
  }
</style>
