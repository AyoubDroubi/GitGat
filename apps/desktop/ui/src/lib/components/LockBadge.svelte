<script module lang="ts">
  /**
   * lockable: lockable file nobody holds (dashed chip).
   * yours / theirs: held by you / a teammate (Plan 5; theirs shown via mock).
   * stale: lock service offline, cached answer.
   */
  export type LockState = "lockable" | "yours" | "theirs" | "stale";
</script>

<script lang="ts">
  import Icon from "./Icon.svelte";

  let {
    state,
    owner,
    age,
  }: { state: LockState; owner?: string; age?: string } = $props();

  // First name in the chip, full name for assistive tech.
  const shortOwner = $derived(owner?.split(" ")[0] ?? "Someone");
  const visible = $derived(
    state === "lockable"
      ? "Lockable"
      : state === "yours"
        ? "Yours"
        : state === "stale"
          ? "Stale"
          : age
            ? `${shortOwner} · ${age}`
            : shortOwner,
  );
  const hint = $derived(
    state === "lockable"
      ? "Lockable file, not locked"
      : state === "yours"
        ? "Locked by you"
        : state === "stale"
          ? "Lock state from cache, lock service offline"
          : `Locked by ${owner ?? "a teammate"}`,
  );
</script>

<span class={["badge", state]} title={hint}>
  <Icon name={state === "lockable" ? "lock-open" : "lock"} size={11} />
  {#if state === "theirs"}<span class="sr-only">Locked by </span>{/if}{visible}
  {#if state === "theirs" && owner && owner !== shortOwner}<span class="sr-only"> ({owner})</span>{/if}
</span>

<style>
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: none;
    border-radius: var(--radius-badge);
    padding: 3px 8px;
    font-size: 11px;
    font-weight: 600;
    line-height: 1.3;
    white-space: nowrap;
  }
  .yours {
    background: var(--lock-mine-bg);
    color: var(--lock-mine-text);
  }
  .theirs {
    background: var(--lock-theirs-bg);
    color: var(--lock-theirs-text);
  }
  .lockable {
    border: 1px dashed var(--chip-dashed);
    color: var(--text-2);
    padding: 2px 7px;
  }
  .stale {
    background: var(--stale-bg);
    color: var(--text-4);
  }
</style>
