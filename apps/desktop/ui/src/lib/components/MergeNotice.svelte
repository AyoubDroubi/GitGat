<script lang="ts">
  import { firstClick } from "../clicks";
  import { splitPath } from "../format";
  import { changes } from "../stores/changes.svelte";
  import Icon from "./Icon.svelte";

  const NAME = { merge: "merge", rebase: "rebase", cherry_pick: "cherry-pick", revert: "revert" } as const;

  let dialog: HTMLDialogElement | undefined = $state();
  let keep: HTMLButtonElement | undefined = $state();

  const merging = $derived(changes.view?.merging ?? null);
  const name = $derived(merging ? NAME[merging.what] : "");
  const left = $derived(changes.openConflicts);
  /** Solved with the own version: such a file is like in the last commit, so no list has it. */
  const unlisted = $derived(
    (merging?.solved ?? []).filter((path) => !changes.view?.entries.some((e) => e.path === path)),
  );

  function ask() {
    if (!dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    keep?.focus();
  }

  function close() {
    if (!dialog?.open) return;
    if (typeof dialog.close === "function") dialog.close();
    else dialog.removeAttribute("open");
  }

  // The question is about this merge only.
  $effect(() => {
    if (merging?.what !== "merge") close();
  });
</script>

{#if merging}
  <div class="merge-notice" role="status" aria-label="Unfinished {name}">
    <Icon name="alert" size={16} />
    <div class="merge-text">
      {#if merging.what === "merge"}
        <span>
          A merge is not finished.
          {left === 0 ? "No conflict is left." : left === 1 ? "1 file still has a conflict." : `${left} files still have a conflict.`}
        </span>
        {#each unlisted.slice(0, 3) as path (path)}
          <span>
            <bdi dir="ltr" title={path}>{splitPath(path).name}</bdi>: your version stays.
            <button type="button" class="merge-link" onclick={() => (changes.choosing = path)}>Choose again</button>
          </span>
        {/each}
        {#if unlisted.length > 3}<span>Your version of {unlisted.length - 3} more files stays.</span>{/if}
        <button type="button" class="merge-action" disabled={changes.busy || changes.gitLocked} onclick={ask}>Abort merge…</button>
      {:else}
        <span>A {name} was started in another program. Finish or abort it there.</span>
      {/if}
    </div>
  </div>
{/if}

<dialog bind:this={dialog} class="abort" aria-labelledby="abort-title">
  <h2 id="abort-title">Abort the merge?</h2>
  <p>Files go back to how they were before the merge. Choices you made for conflicts are lost. Gate keeps what those files hold now for 14 days.</p>
  <div class="abort-actions">
    <button type="button" class="merge-action" bind:this={keep} onclick={close}>Keep merging</button>
    <button
      type="button"
      class="merge-action danger"
      onclick={firstClick(() => {
        close();
        void changes.abortMerge();
      })}>Abort merge</button
    >
  </div>
</dialog>

<style>
  .merge-notice {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin: 12px 12px 0;
    padding: 12px;
    border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent);
    border-radius: var(--r-md);
    background: var(--warn-soft);
    color: var(--fg-0);
    font-size: var(--fs-sm);
    line-height: 1.5;
    flex: none;
  }
  .merge-notice :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--warn);
  }
  .merge-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    overflow-wrap: anywhere;
  }
  .merge-link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--volt-text);
    font-weight: 600;
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .merge-action {
    margin-top: 4px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  .merge-action:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .merge-action:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
  }
  .merge-action.danger {
    color: var(--err);
  }
  .abort {
    box-sizing: border-box;
    width: min(440px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .abort::backdrop {
    background: var(--overlay);
  }
  .abort h2 {
    margin: 0 0 8px;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
  }
  .abort p {
    margin: 0 0 16px;
    color: var(--fg-1);
    line-height: 1.5;
  }
  .abort-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
