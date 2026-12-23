<script module lang="ts">
  /**
   * lockable: lockable file nobody holds (dashed chip).
   * yours / theirs: held by you / a teammate (Plan 5; theirs shown via mock).
   * stale: a teammate has held it too long (clock icon, darker than theirs).
   * A lock service that is offline is not a badge state: the Keeper banner
   * carries it.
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
  const held = $derived(state === "theirs" || state === "stale");
  const visible = $derived(
    state === "lockable" ? "Lockable" : state === "yours" ? "Yours" : age ? `${shortOwner} · ${age}` : shortOwner,
  );
  const hint = $derived(
    state === "lockable"
      ? "Lockable file, not locked"
      : state === "yours"
        ? "Locked by you"
        : state === "stale"
          ? `Locked by ${owner ?? "a teammate"}${age ? ` for ${age}` : ""}, held too long`
          : `Locked by ${owner ?? "a teammate"}`,
  );
</script>

<span class={["lock", state]} title={hint}>
  <Icon name={state === "lockable" ? "lock-open" : state === "stale" ? "clock" : "lock"} size={11} />
  {#if held}<span class="sr-only">Locked by </span>{/if}{visible}
  {#if held && owner && owner !== shortOwner}<span class="sr-only"> ({owner})</span>{/if}
  {#if state === "stale"}<span class="sr-only">, held too long</span>{/if}
</span>

<style>
  /* Barrage Gate LockBadge: 11px/600 pill with a tinted fill; icon and words, never colour alone. */
  .lock {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: none;
    height: 22px;
    border: 1px solid;
    border-radius: var(--r-pill);
    padding: 0 8px 0 7px;
    font-size: var(--fs-xs);
    font-weight: 600;
    white-space: nowrap;
  }
  .lock :global(svg) {
    flex: none;
  }
  .yours {
    border-color: var(--lock-mine);
    background: var(--lock-mine-soft);
    color: var(--lock-mine-text);
  }
  .theirs {
    border-color: var(--lock-theirs);
    background: var(--lock-theirs-soft);
    color: var(--lock-theirs-text);
  }
  .stale {
    border-color: var(--lock-stale);
    background: var(--lock-stale-soft);
    color: var(--lock-stale-text);
  }
  .lockable {
    border: 1px dashed var(--lock-lockable);
    background: transparent;
    color: var(--lock-lockable-text);
  }
  .lockable :global(svg) {
    color: var(--lock-lockable);
  }
</style>
