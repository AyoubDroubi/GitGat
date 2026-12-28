<script lang="ts">
  import { tick } from "svelte";
  import * as api from "../api";
  import { exactTime, historyDate, shortId } from "../format";
  import { changes } from "../stores/changes.svelte";
  import { history } from "../stores/history.svelte";
  import { repo } from "../stores/repo.svelte";
  import { toasts } from "../stores/toast.svelte";
  import type { HistoryRow, RevertView } from "../types";

  /** More than this is not drawn at once. */
  const MOST = 200;

  let dialog: HTMLDialogElement | undefined = $state();
  let first: HTMLButtonElement | undefined = $state();
  let plan = $state<RevertView | null>(null);
  let id = $state("");
  let working = $state(false);
  let asked = 0;

  const count = (n: number) => (n === 1 ? "One file" : `${n} files`);

  /** Looks first, and only then asks. */
  export async function ask(row: HistoryRow): Promise<void> {
    const mine = ++asked;
    const here = repo.here();
    try {
      const found = await api.revertPreview(row.id);
      if (mine !== asked || !here.isOpen() || !dialog) return;
      plan = found;
      id = row.id;
      await tick();
      if (typeof dialog.showModal === "function") dialog.showModal();
      else dialog.setAttribute("open", "");
      first?.focus();
    } catch (e) {
      here.failed(e);
    }
  }

  function close() {
    if (!dialog?.open) return;
    if (typeof dialog.close === "function") dialog.close();
    else dialog.removeAttribute("open");
  }

  // A question about one repository must not be answered for another.
  $effect(() => {
    void repo.opened;
    asked++;
    close();
  });

  async function go() {
    if (!plan || working) return;
    const here = repo.here();
    working = true;
    try {
      const made = await api.revert(id, plan.head);
      toasts.success(here.say(`Made ${shortId(made)}, which undoes ${shortId(id)}.`));
    } catch (e) {
      here.failed(e);
    } finally {
      working = false;
      if (here.isOpen()) {
        close();
        void repo.refreshHead();
        void changes.refresh();
        void history.refresh();
      }
    }
  }
</script>

{#snippet list(files: RevertView["since"])}
  <ul>
    {#each files.slice(0, MOST) as f (f.path)}
      <li>
        <bdi class="mono" dir="ltr">{f.path}</bdi>
        {#if f.authorName}<span title={exactTime(f.time)}><bdi>{f.authorName}</bdi> · {historyDate(f.time)}</span>{/if}
      </li>
    {/each}
    {#if files.length > MOST}<li><span>and {files.length - MOST} more</span></li>{/if}
  </ul>
{/snippet}

<dialog
  bind:this={dialog}
  class="revert"
  aria-labelledby="revert-title"
  aria-busy={working}
  oncancel={(e) => {
    if (working) e.preventDefault();
  }}
>
  {#if plan && plan.since.length > 0}
    <h2 id="revert-title">This commit can’t be undone cleanly</h2>
    <p>{count(plan.since.length)} {plan.since.length === 1 ? "was" : "were"} changed again after it. Gate did not change anything.</p>
    <h3>Changed since</h3>
    {@render list(plan.since)}
    <div class="actions"><button type="button" bind:this={first} onclick={close}>Close</button></div>
  {:else if plan && plan.inTheWay.length > 0}
    <h2 id="revert-title">Commit or discard your changes first</h2>
    <p>
      {count(plan.inTheWay.length)} of this commit {plan.inTheWay.length === 1 ? "has" : "have"} changes that you have not
      committed. Gate did not change anything.
    </p>
    <h3>Not committed</h3>
    {@render list(plan.inTheWay.map((path) => ({ path, yours: null, authorName: "", time: 0 })))}
    <div class="actions"><button type="button" bind:this={first} onclick={close}>Close</button></div>
  {:else if plan}
    <h2 id="revert-title">Make a new commit that undoes this one?</h2>
    <p><bdi>{plan.summary}</bdi>, {shortId(id)}. The old commit stays in the history. Nothing is pushed.</p>
    <h3>{plan.files.length === 1 ? "1 file changes" : `${plan.files.length} files change`}</h3>
    <ul>
      {#each plan.files.slice(0, MOST) as path (path)}
        <li><bdi class="mono" dir="ltr">{path}</bdi><span>goes back</span></li>
      {/each}
      {#if plan.files.length > MOST}<li><span>and {plan.files.length - MOST} more</span></li>{/if}
    </ul>
    <div class="actions">
      <button type="button" bind:this={first} disabled={working} onclick={close}>Cancel</button>
      <button type="button" class="go" disabled={working} onclick={() => void go()}>
        {working ? "Making the commit…" : "Make the commit"}
      </button>
    </div>
  {/if}
</dialog>

<style>
  .revert {
    box-sizing: border-box;
    width: min(540px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .revert::backdrop {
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
    margin: 0 0 4px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  ul {
    list-style: none;
    margin: 0 0 14px;
    padding: 2px 12px;
    max-height: 200px;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--bg-0);
  }
  li {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 14px;
    padding: 7px 0;
    border-top: 1px solid var(--line);
  }
  li:first-child {
    border-top: 0;
  }
  li > .mono {
    min-width: 0;
    overflow-wrap: anywhere;
    font-size: var(--fs-sm);
  }
  li > span {
    flex: none;
    max-width: 45%;
    overflow-wrap: anywhere;
    color: var(--fg-2);
    font-size: var(--fs-xs);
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
