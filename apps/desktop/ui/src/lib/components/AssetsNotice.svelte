<script lang="ts">
  import { tick, untrack } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";
  import { howFar } from "../progress";
  import { sync } from "../stores/sync.svelte";
  import { toasts } from "../stores/toast.svelte";
  import Icon from "./Icon.svelte";

  let missing = $state<string[]>([]);
  /** What the open dialog names: all that is missing, or what the server lacks. */
  let shown = $state<{ files: string[]; wanted: number | null }>({ files: [], wanted: null });
  let dialog: HTMLDialogElement | undefined = $state();
  let closing: HTMLButtonElement | undefined = $state();
  let asked = 0;

  const assets = (n: number) => (n === 1 ? "1 asset" : `${n.toLocaleString("en")} assets`);

  // A pull or a switch can leave some behind, here or in another program.
  $effect(() => {
    void repo.opened;
    untrack(() => {
      missing = [];
      setOpen(dialog, false);
      void look();
    });
    return changes.onExternalChange(() => void look());
  });

  async function look() {
    if (!repo.summary) return;
    const mine = ++asked;
    try {
      const found = await api.missingAssets();
      if (mine === asked) missing = found;
    } catch {
      // Only a hint: the last answer stays.
    }
  }

  async function show(files: string[], wanted: number | null) {
    shown = { files, wanted };
    await tick();
    setOpen(dialog, true);
    closing?.focus();
  }

  async function download() {
    const wanted = missing.length;
    const lacking = await sync.download();
    if (lacking && lacking.length > 0) await show(lacking, wanted);
    await look();
  }

  async function copy() {
    try {
      await navigator.clipboard.writeText(shown.files.join("\n"));
      toasts.success("Copied the names");
    } catch (e) {
      toasts.error(e);
    }
  }
</script>

{#if missing.length > 0}
  <div class="notice" role="status" aria-label="Missing assets">
    <Icon name="alert" size={16} />
    <span class="text">
      {assets(missing.length)}
      {missing.length === 1 ? "was" : "were"} not downloaded. Unreal can’t open {missing.length === 1 ? "it" : "them"}.
    </span>
    {#if sync.downloading}
      {#if sync.progress}<span>{howFar(sync.progress)}</span>{/if}
      <button type="button" disabled={sync.cancelling} onclick={() => void sync.cancel()}>Cancel</button>
    {:else}
      <button type="button" disabled={sync.waiting !== null} title={sync.waiting ?? undefined} onclick={() => void download()}>
        Download
      </button>
    {/if}
    <button type="button" onclick={() => void show(missing, null)}>Show {missing.length === 1 ? "it" : "them"}</button>
  </div>
{/if}

<dialog bind:this={dialog} class="missing-assets" aria-labelledby="missing-assets-title">
  {#if shown.wanted === null}
    <h2 id="missing-assets-title">{assets(shown.files.length)} not downloaded</h2>
  {:else}
    <h2 id="missing-assets-title">{assets(shown.files.length)} {shown.files.length === 1 ? "is" : "are"} not on the server</h2>
    <p>
      {(shown.wanted - shown.files.length).toLocaleString("en")} of {shown.wanted.toLocaleString("en")} were downloaded. The server
      does not have {shown.files.length === 1 ? "this file" : "these files"} either. Ask whoever pushed
      {shown.files.length === 1 ? "it" : "them"} to push again.
    </p>
  {/if}
  <ul>
    {#each shown.files as file (file)}<li><bdi dir="ltr">{file}</bdi></li>{/each}
  </ul>
  <div class="actions">
    <button type="button" bind:this={closing} onclick={() => setOpen(dialog, false)}>Close</button>
    <button type="button" onclick={() => void copy()}>Copy the names</button>
  </div>
</dialog>

<style>
  dialog {
    box-sizing: border-box;
    width: min(560px, calc(100vw - 48px));
    max-height: calc(100vh - 48px);
    overflow: auto;
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  dialog::backdrop {
    background: var(--overlay);
  }
  h2 {
    margin: 0 0 8px;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
  }
  p {
    margin: 0 0 14px;
    color: var(--fg-1);
    line-height: 1.5;
  }
  /* In sight also when the window is low and the dialog scrolls. */
  .actions {
    position: sticky;
    bottom: -20px;
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin: 0 -20px -20px;
    padding: 12px 20px 20px;
    background: var(--bg-1);
  }
  button {
    padding: 6px 12px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  button:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  button:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
  ul {
    max-height: 320px;
    margin: 0 0 14px;
    padding: 0;
    overflow: auto;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  li {
    padding: 9px 12px;
    font-family: var(--font-mono);
    font-size: 12px;
    overflow-wrap: anywhere;
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  .notice {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: center;
    margin: 12px 12px 0;
    padding: 12px;
    border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent);
    border-radius: var(--r-md);
    background: var(--warn-soft);
    color: var(--fg-0);
    font-size: var(--fs-sm);
    line-height: 1.5;
  }
  .notice :global(svg) {
    flex: none;
    color: var(--warn);
  }
  .text {
    flex: 1 1 180px;
    min-width: 0;
  }
</style>
