<script lang="ts">
  import { onMount } from "svelte";
  import * as api from "../api";
  import type { Engine } from "../types";
  import Icon from "./Icon.svelte";

  let engines = $state.raw<Engine[] | null>(null);
  let problem = $state<string | null>(null);
  let addButton: HTMLButtonElement | undefined = $state();
  let busy = $state(false);

  const text = (e: unknown) => {
    const error = api.toApiError(e);
    return error.kind === "not_an_engine" ? "This folder doesn't contain Unreal Editor." : error.message;
  };

  onMount(() => {
    api
      .unrealEngines()
      .then((found) => (engines ??= found))
      .catch((e) => (problem = text(e)));
  });

  /** `change` answers with the new list, or null when nothing was chosen. */
  async function run(change: () => Promise<Engine[] | null>) {
    if (busy) return;
    busy = true;
    problem = null;
    try {
      engines = (await change()) ?? engines;
    } catch (e) {
      problem = text(e);
    } finally {
      busy = false;
    }
  }

  const add = () =>
    run(async () => {
      const folder = await api.pickFolder("Add engine folder");
      return folder ? api.addEngineFolder(folder) : null;
    });

  async function remove(folder: string) {
    await run(() => api.removeEngineFolder(folder));
    // The button that had the keyboard is gone.
    if (!problem) addButton?.focus();
  }
</script>

<section aria-labelledby="unreal-title">
  <h2 id="unreal-title">Unreal Editor</h2>
  {#if engines?.length}
    <dl>
      {#each engines as engine (engine.folder)}
        <div class="item">
          <dt>{engine.version}</dt>
          <dd><code><bdi dir="ltr">{engine.folder}</bdi></code></dd>
          {#if engine.added}
            <dd class="action">
              <button type="button" aria-label="Remove {engine.folder}" disabled={busy} onclick={() => remove(engine.folder)}>
                Remove
              </button>
            </dd>
          {/if}
        </div>
      {/each}
    </dl>
  {/if}
  <div class="item">
    <span class="says" role="status">
      {#if problem}
        <span class="missing refused"><Icon name="alert" size={14} />{problem}</span>
      {:else if engines?.length === 0}
        <span class="missing"><Icon name="alert" size={14} />No Unreal Engine was found on this computer.</span>
      {:else if !engines}
        <span class="note">Checking…</span>
      {/if}
    </span>
    <button type="button" bind:this={addButton} onclick={add} disabled={busy}>Add engine folder…</button>
  </div>
  <p class="note">Compare uses the version each project asks for.<br />Saved on this computer only. A repository can't change it.</p>
</section>

<style>
  section {
    background: var(--bg-1);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
  }
  dl,
  p {
    margin: 0;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 16px;
    min-height: 44px;
    padding: 8px 0;
    border-top: 1px solid var(--line);
  }
  h2 + .item,
  dl > .item:first-child {
    border-top: 0;
  }
  dt {
    width: 160px;
    flex: none;
    font-weight: 600;
    color: var(--fg-0);
  }
  dd {
    margin: 0;
    min-width: 0;
  }
  .action {
    flex: none;
    margin-left: auto;
  }
  code {
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    color: var(--fg-1);
    overflow-wrap: anywhere;
  }
  .says {
    flex: 1;
    min-width: 0;
  }
  .missing {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--fg-0);
    font-weight: 600;
  }
  .missing :global(svg) {
    flex: none;
    color: var(--warn);
  }
  .refused :global(svg) {
    color: var(--err);
  }
  .note {
    font-size: var(--fs-sm);
    color: var(--fg-2);
  }
  button {
    flex: none;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 8px 14px;
    color: var(--fg-0);
    white-space: nowrap;
  }
  button:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  button:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
</style>
