<script lang="ts">
  import { tick } from "svelte";
  import { exactTime, splitPath } from "../format";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";
  import type { FoundCommit } from "../types";

  let dialog: HTMLDialogElement | undefined = $state();
  let cancel: HTMLButtonElement | undefined = $state();
  let asked = $state.raw<{ path: string; row: FoundCommit } | null>(null);
  let working = $state(false);

  export async function ask(path: string, row: FoundCommit): Promise<void> {
    asked = { path, row };
    await tick();
    if (!dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    cancel?.focus();
  }

  function close() {
    if (!dialog?.open) return;
    if (typeof dialog.close === "function") dialog.close();
    else dialog.removeAttribute("open");
  }

  // A question about one repository must not be answered for another.
  $effect(() => {
    void repo.opened;
    close();
  });

  async function go() {
    if (!asked || working) return;
    working = true;
    try {
      await changes.putOldVersion(asked.path, asked.row.id, asked.row.path ?? asked.path);
    } finally {
      working = false;
      close();
    }
  }
</script>

<dialog
  bind:this={dialog}
  class="put-version"
  aria-labelledby="put-version-title"
  aria-busy={working}
  oncancel={(e) => {
    if (working) e.preventDefault();
  }}
>
  {#if asked}
    <h2 id="put-version-title">Put this version in the folder?</h2>
    <p>
      <bdi dir="ltr">{splitPath(asked.path).name}</bdi> goes back to how <bdi>{asked.row.authorName}</bdi> left it on
      {exactTime(asked.row.time)}. It then stands in Changes like any other change. Nothing is sent.
    </p>
    <p class="quiet">Other assets are not changed.</p>
    <div class="actions">
      <button type="button" bind:this={cancel} disabled={working} onclick={close}>Cancel</button>
      <button type="button" class="go" disabled={working} onclick={() => void go()}>
        {working ? "Putting it there…" : "Put it in the folder"}
      </button>
    </div>
  {/if}
</dialog>

<style>
  .put-version {
    box-sizing: border-box;
    width: min(540px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .put-version::backdrop {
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
  .quiet {
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .actions button {
    padding: 6px 12px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  .actions button:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .actions button:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
  .actions .go,
  .actions .go:hover:not(:disabled) {
    background: var(--grad-volt);
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 600;
  }
  .actions .go:disabled {
    background: var(--bg-2);
  }
</style>
