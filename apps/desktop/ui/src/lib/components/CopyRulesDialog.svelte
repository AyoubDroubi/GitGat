<script lang="ts">
  import { tick } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { friendlyMessage } from "../messages";
  import { repo } from "../stores/repo.svelte";
  import type { CopiedRules, RuleLines } from "../types";

  let { ondone }: { ondone: (count: number, copied: CopiedRules) => void } = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  let cancel: HTMLButtonElement | undefined = $state();
  let from = $state("");
  let found = $state.raw<RuleLines | null>(null);
  let error = $state<string | null>(null);
  let writing = $state(false);
  let asked = 0;

  const others = $derived(repo.recents.filter((r) => r.exists && r.path !== repo.summary?.root));
  const total = $derived((found?.ignore.length ?? 0) + (found?.attributes.length ?? 0));

  export async function open(): Promise<void> {
    from = others[0]?.path ?? "";
    setOpen(dialog, true);
    void look();
    await tick();
    cancel?.focus();
  }

  async function look() {
    const mine = ++asked;
    found = error = null;
    if (!from) return;
    try {
      const next = await api.rulesToCopy(from);
      if (mine === asked) found = next;
    } catch (e) {
      if (mine === asked) error = friendlyMessage(api.toApiError(e));
    }
  }

  function shut() {
    asked++;
    setOpen(dialog, false);
  }

  // The rules that were offered are for the repository before.
  $effect(() => {
    void repo.opened;
    shut();
  });

  async function add(e: SubmitEvent) {
    e.preventDefault();
    if (writing || !found || total === 0) return;
    const here = repo.here();
    writing = true;
    error = null;
    try {
      const copied = await api.copyRules(found.ignore, found.attributes);
      if (!here.isOpen()) return;
      shut();
      ondone(total, copied);
    } catch (err) {
      if (here.isOpen() && dialog?.open) error = friendlyMessage(api.toApiError(err));
      else here.failed(err);
    } finally {
      writing = false;
    }
  }
</script>

<dialog bind:this={dialog} aria-labelledby="copy-title" onclose={shut}>
  <form onsubmit={add}>
    <h2 id="copy-title">Copy rules from another repository</h2>
    {#if others.length === 0}
      <p>Open the other repository in Gate once. It is offered here then.</p>
    {:else}
      <p>Only lines that are not here yet. Your own lines and their order stay as they are.</p>
      <label>
        Repository
        <select bind:value={from} disabled={writing} onchange={() => void look()}>
          {#each others as r (r.path)}<option value={r.path}>{r.name}</option>{/each}
        </select>
      </label>
      {#if found && total === 0}<p>Every rule there is here already.</p>{/if}
      {#each [[".gitignore", found?.ignore], [".gitattributes", found?.attributes]] as const as [name, lines] (name)}
        {#if lines && lines.length > 0}
          <h3>What is added to <bdi dir="ltr">{name}</bdi></h3>
          <pre dir="ltr">{lines.join("\n")}</pre>
        {/if}
      {/each}
    {/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" bind:this={cancel} onclick={shut}>{writing ? "Close" : "Cancel"}</button>
      <button type="submit" class="go" disabled={writing || total === 0}>
        {writing ? "Adding…" : total === 1 ? "Add 1 rule" : `Add ${total} rules`}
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
  h3 {
    margin: 0 0 6px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0 0 14px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  select {
    padding: 8px 10px;
    background: var(--bg-2);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
    font: inherit;
  }
  pre {
    max-height: 200px;
    margin: 0 0 14px;
    padding: 10px 12px;
    overflow-x: auto;
    background: var(--bg-0);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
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
</style>
