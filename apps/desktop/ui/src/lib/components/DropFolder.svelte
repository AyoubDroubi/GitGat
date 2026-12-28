<script lang="ts">
  import { onMount } from "svelte";
  import * as api from "../api";
  import { route } from "../route.svelte";
  import { repo } from "../stores/repo.svelte";

  let over = $state<string | null>(null);
  const name = $derived(over?.split(/[\\/]/).filter(Boolean).at(-1) ?? "");

  /** A question waits for its answer first. */
  const isOff = () => repo.opening || document.querySelector("dialog[open]") !== null;

  async function onDrag(path: string | null, dropped: boolean) {
    over = dropped || isOff() ? null : path;
    if (!dropped || path === null || isOff()) return;
    if (await repo.open(path)) route.go("changes");
  }

  onMount(() => {
    let stop: (() => void) | null = null;
    let gone = false;
    void api.onDrag((path, dropped) => void onDrag(path, dropped)).then((s) => (gone ? s() : (stop = s)));
    return () => {
      gone = true;
      stop?.();
    };
  });
</script>

{#if over !== null}
  <div class="drop" role="status">
    <strong>Drop the folder to open it</strong>
    <bdi dir="ltr">{name}</bdi>
  </div>
{/if}

<style>
  .drop {
    position: fixed;
    inset: 12px;
    z-index: 40;
    display: grid;
    place-content: center;
    gap: 6px;
    border: 2px dashed var(--volt-text);
    border-radius: var(--r-md);
    background: color-mix(in srgb, var(--bg-0) 88%, transparent);
    color: var(--fg-0);
    text-align: center;
    pointer-events: none;
  }
  .drop bdi {
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
</style>
