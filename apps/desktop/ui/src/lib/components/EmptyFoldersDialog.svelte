<script lang="ts">
  import { untrack } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { friendlyMessage } from "../messages";
  import { repo } from "../stores/repo.svelte";

  let {
    open,
    onclose,
    onkept,
  }: {
    open: boolean;
    onclose: () => void;
    /** Those that got a `.gitkeep`. */
    onkept: (folders: string[]) => void;
  } = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  let cancel: HTMLButtonElement | undefined = $state();
  /** Null while they are looked for. */
  let folders = $state<string[] | null>(null);
  let chosen = $state<string[]>([]);
  let writing = $state(false);
  let error = $state<string | null>(null);
  let asked = 0;

  $effect(() => {
    const next = open;
    untrack(() => {
      asked++;
      if (next) void look();
      setOpen(dialog, next);
      if (next) cancel?.focus();
    });
  });

  async function look() {
    const mine = asked;
    folders = null;
    chosen = [];
    error = null;
    try {
      const found = await api.emptyFolders();
      if (mine === asked) folders = found;
    } catch (e) {
      if (mine !== asked) return;
      folders = [];
      error = friendlyMessage(api.toApiError(e));
    }
  }

  async function keep(e: SubmitEvent) {
    e.preventDefault();
    if (writing || chosen.length === 0) return;
    const here = repo.here();
    writing = true;
    error = null;
    try {
      const kept = await api.keepFolders($state.snapshot(chosen));
      if (here.isOpen()) onkept(kept);
    } catch (err) {
      if (here.isOpen()) error = friendlyMessage(api.toApiError(err));
      else here.failed(err);
    } finally {
      writing = false;
    }
  }
</script>

<dialog bind:this={dialog} class="empty-folders" aria-labelledby="empty-folders-title" {onclose}>
  <form onsubmit={keep}>
    <h2 id="empty-folders-title">Keep empty folders</h2>
    <p>
      Git keeps no empty folders, so your team does not get these. Gate puts an empty file called
      <bdi dir="ltr">.gitkeep</bdi> in each one you tick.
    </p>
    {#if folders === null}
      <p aria-busy="true">Looking for empty folders…</p>
    {:else if folders.length === 0}
      {#if !error}<p>There is no empty folder.</p>{/if}
    {:else}
      <ul>
        {#each folders as folder (folder)}
          <li>
            <label><input type="checkbox" value={folder} bind:group={chosen} /> <bdi class="mono" dir="ltr">{folder}/</bdi></label>
          </li>
        {/each}
      </ul>
    {/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" bind:this={cancel} onclick={onclose}>Cancel</button>
      <button type="submit" class="go" disabled={writing || chosen.length === 0}>
        {chosen.length === 1 ? "Keep 1 folder" : `Keep ${chosen.length} folders`}
      </button>
    </div>
  </form>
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
  small {
    display: block;
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .error {
    color: var(--err);
  }
  /* In sight also when the window is low and the dialog scrolls. */
  .actions {
    position: sticky;
    bottom: 0;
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
  .go:not(:disabled),
  .go:hover:not(:disabled) {
    background: var(--grad-volt);
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 600;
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
  li + li {
    border-top: 1px solid var(--line);
  }
  label {
    display: flex;
    gap: 10px;
    padding: 9px 12px;
  }
  .mono {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
</style>
