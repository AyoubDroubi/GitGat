<script lang="ts">
  import { tick, untrack } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { formatBytes } from "../format";
  import { friendlyMessage } from "../messages";
  import { repo } from "../stores/repo.svelte";
  import type { Protected, Unprotected } from "../types";

  let {
    types,
    onclose,
    ondone,
  }: {
    /** The types to choose from; null while the dialog is closed. */
    types: Unprotected[] | null;
    onclose: () => void;
    ondone: (count: number, made: Protected) => void;
  } = $props();

  /** What every Unreal project has. The others are a choice of the team. */
  const USUAL = [".uasset", ".umap"];

  let dialog: HTMLDialogElement | undefined = $state();
  let cancel: HTMLButtonElement | undefined = $state();
  /** What the dialog shows: stays while it closes. */
  let shown = $state.raw<Unprotected[]>([]);
  let chosen = $state<string[]>([]);
  /** Second step: some of the files are in Git already. */
  let asking = $state(false);
  let writing = $state(false);
  let error = $state<string | null>(null);

  const picked = $derived(shown.filter((t) => chosen.includes(t.ending)));
  const inGit = $derived(picked.reduce((sum, t) => sum + t.inGit, 0));
  const count = (n: number, one: string) => (n === 1 ? `1 ${one}` : `${n.toLocaleString("en")} ${one}s`);

  $effect(() => {
    const next = types;
    untrack(() => {
      if (next) {
        shown = next;
        chosen = next.map((t) => t.ending).filter((e) => USUAL.includes(e));
        asking = false;
        error = null;
      }
      setOpen(dialog, next !== null);
      // The buttons are drawn only now that there are types.
      if (next) void tick().then(() => cancel?.focus());
    });
  });

  async function write(e: SubmitEvent) {
    e.preventDefault();
    if (writing || picked.length === 0) return;
    if (inGit > 0 && !asking) {
      asking = true;
      await tick();
      cancel?.focus();
      return;
    }
    const here = repo.here();
    writing = true;
    error = null;
    try {
      const made = await api.protect(picked.map((t) => t.ending));
      if (here.isOpen()) ondone(picked.length, made);
    } catch (err) {
      // In a closed dialog nobody would see it.
      if (here.isOpen() && types) error = friendlyMessage(api.toApiError(err));
      else here.failed(err);
    } finally {
      writing = false;
    }
  }
</script>

<dialog bind:this={dialog} aria-labelledby="protect-title" {onclose}>
  {#if shown.length > 0}
    <form onsubmit={write}>
      {#if asking}
        <h2 id="protect-title">{count(inGit, "asset")} {inGit === 1 ? "is" : "are"} already in Git without LFS</h2>
        <p>
          They will show as changed one by one, until someone moves them all. Agree with your team first. The old versions
          stay in the history, so the repository does not get smaller.
        </p>
      {:else}
        <h2 id="protect-title">Protect file types</h2>
        <p>These files can’t be joined line by line. Protected, they are kept in Git LFS and marked for locking. Gate cannot lock files yet.</p>
        <ul>
          {#each shown as t (t.ending)}
            <li>
              <label>
                <input type="checkbox" value={t.ending} bind:group={chosen} />
                <span>
                  <bdi class="mono" dir="ltr">{t.ending}</bdi>
                  <small>{count(t.files, "file")}, {formatBytes(t.bytes)}</small>
                </span>
              </label>
            </li>
          {/each}
        </ul>
        {#if picked.length > 0}
          <h3>What is added to <bdi dir="ltr">.gitattributes</bdi></h3>
          <pre dir="ltr">{picked.map((t) => `*${t.ending} filter=lfs diff=lfs merge=lfs -text lockable`).join("\n")}</pre>
        {/if}
      {/if}
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="actions">
        <button type="button" bind:this={cancel} onclick={onclose}>{writing ? "Close" : "Cancel"}</button>
        <button type="submit" class="go" disabled={writing || picked.length === 0}>
          {writing ? "Writing…" : asking ? "Only write the rules" : `Write ${count(picked.length, "rule")}`}
        </button>
      </div>
    </form>
  {/if}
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
  h3 {
    margin: 0 0 6px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  pre {
    margin: 0 0 14px;
    padding: 10px 12px;
    overflow-x: auto;
    background: var(--bg-0);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    font-size: var(--fs-sm);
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
