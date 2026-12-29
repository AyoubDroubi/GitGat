<script lang="ts">
  import { untrack } from "svelte";
  import * as api from "../lib/api";
  import { firstClick } from "../lib/clicks";
  import { exactTime, historyDate, splitPath } from "../lib/format";
  import { friendlyMessage } from "../lib/messages";
  import { changes } from "../lib/stores/changes.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import { refreshAfterGitChange } from "../lib/stores/sync.svelte";
  import { toasts } from "../lib/stores/toast.svelte";

  let { onclose }: { onclose: () => void } = $props();

  interface Row {
    key: string;
    title: string;
    kind: string;
    /** Milliseconds since 1970. */
    time: number;
    back: () => Promise<void>;
  }

  /** Names of files in one line, before "and N more". */
  const NAMED = 3;

  let rows = $state.raw<Row[] | null>(null);
  let error = $state<string | null>(null);
  let working = $state(false);
  /** The discard whose files changed since: asks before it replaces them. */
  let asking = $state<{ id: string; left: string[] } | null>(null);
  let dialog: HTMLDialogElement | undefined = $state();
  let cancelButton: HTMLButtonElement | undefined = $state();

  const files = (n: number) => (n === 1 ? "1 file" : `${n} files`);
  function names(paths: string[]): string {
    const some = paths.slice(0, NAMED).map((p) => splitPath(p).name).join(", ");
    return paths.length > NAMED ? `${some} and ${paths.length - NAMED} more` : some;
  }

  async function read() {
    const here = repo.here();
    try {
      const [discards, commits] = await Promise.all([api.kept(), api.keptCommits()]);
      if (!here.isOpen()) return;
      rows = [
        ...discards.map((d) => ({
          key: `files ${d.id}`,
          title: d.files.length === 1 ? names(d.files) : `${files(d.files.length)}: ${names(d.files)}`,
          kind: d.files.length === 1 ? "Discarded file" : "Discarded files",
          time: d.time,
          back: () => filesBack(d.id),
        })),
        ...commits.map((c) => ({
          key: `commit ${c.id}`,
          title: c.branch ?? c.tag ?? c.summary,
          kind: c.branch !== null ? `Deleted branch, last commit “${c.summary}”` : c.tag !== null ? `Deleted tag, at the commit “${c.summary}”` : "Commit that you took back",
          time: c.time,
          back: async () => {
            const name = await api.getCommitBack(c.id);
            toasts.success(here.say(c.tag !== null ? `The tag ${name} is back.` : `It is on the branch ${name}.`));
          },
        })),
      ].sort((a, b) => b.time - a.time);
      error = null;
    } catch (e) {
      if (here.isOpen()) error = friendlyMessage(api.toApiError(e));
    }
  }

  async function filesBack(id: string) {
    const left = await api.undoDiscard(id);
    if (left.length === 0) return void toasts.success("The files are back.");
    asking = { id, left };
    if (typeof dialog?.showModal === "function") dialog.showModal();
    else dialog?.setAttribute("open", "");
    cancelButton?.focus();
  }

  async function run(work: () => Promise<unknown>) {
    if (working) return;
    const here = repo.here();
    working = true;
    try {
      await work();
    } catch (e) {
      here.failed(e);
    } finally {
      working = false;
      if (here.isOpen()) await Promise.all([read(), refreshAfterGitChange()]);
    }
  }

  function close() {
    if (!dialog?.open) return;
    if (typeof dialog.close === "function") dialog.close();
    else dialog.removeAttribute("open");
  }

  function replace() {
    const id = asking?.id;
    close();
    if (id) {
      void run(async () => {
        const { failed } = await api.undoDiscardOver(id);
        if (failed) throw failed;
        toasts.success("The older version is back.");
      });
    }
  }

  $effect(() => {
    void repo.opened;
    untrack(() => {
      rows = null;
      close();
      void read();
    });
  });
</script>

<section class="get-back" aria-labelledby="get-back-title">
  <div class="top">
    <h1 id="get-back-title">Get something back</h1>
    <button type="button" class="act" onclick={onclose}>Close</button>
  </div>
  <p>Gate keeps what you threw away for 14 days, only on this computer. When it takes much space, the oldest files go earlier.</p>
  {#if error}
    <p role="alert">{error}</p>
    <button type="button" class="act" onclick={() => void read()}>Try again</button>
  {:else if !rows}
    <p aria-busy="true">Reading what is kept…</p>
  {:else if rows.length === 0}
    <p>Nothing is kept now.</p>
  {:else}
    <ul>
      {#each rows as r (r.key)}
        <li>
          <span class="what"><bdi dir="auto">{r.title}</bdi><span>{r.kind}</span></span>
          <span class="when" title={exactTime(r.time / 1000)}>{historyDate(r.time / 1000)}</span>
          <button
            type="button"
            class="act"
            aria-label="Bring back {r.title}"
            disabled={working || changes.busy || changes.gitLocked}
            onclick={firstClick(() => void run(r.back))}>Bring back</button
          >
        </li>
      {/each}
    </ul>
  {/if}
</section>

<dialog bind:this={dialog} class="replace" aria-labelledby="replace-title" onclose={() => (asking = null)}>
  <h2 id="replace-title">Replace the current {asking?.left.length === 1 ? "version" : "versions"}?</h2>
  <p>
    <bdi dir="ltr">{names(asking?.left ?? [])}</bdi>
    {asking?.left.length === 1 ? "has" : "have"} changed since you discarded {asking?.left.length === 1 ? "it" : "them"}. The
    version of now is kept here too, so you can come back to it.
  </p>
  <div class="actions">
    <button type="button" class="act" bind:this={cancelButton} onclick={close}>Cancel</button>
    <button type="button" class="act" onclick={firstClick(replace)}>Replace it</button>
  </div>
</dialog>

<style>
  .get-back {
    flex: 1;
    min-height: 0;
    padding: 24px;
    overflow-y: auto;
  }
  .top,
  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .top {
    justify-content: space-between;
  }
  .actions {
    justify-content: flex-end;
  }
  h1,
  h2 {
    margin: 0 0 8px;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
  }
  h1 {
    font-size: var(--fs-2xl);
    font-weight: 750;
    line-height: 1.1;
    letter-spacing: -0.02em;
  }
  p {
    margin: 0 0 16px;
    color: var(--fg-1);
    line-height: 1.5;
  }
  ul {
    margin: 0;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 12px 16px;
    border-top: 1px solid var(--line);
  }
  li:first-child {
    border-top: 0;
  }
  .what {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .what span,
  .when {
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .when {
    flex: none;
  }
  .act {
    flex: none;
    padding: 6px 12px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    background: var(--bg-3);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  .act:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .act:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
  .replace {
    box-sizing: border-box;
    width: min(480px, calc(100vw - 48px));
    padding: 20px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    background: var(--bg-1);
    color: var(--fg-0);
    box-shadow: var(--shadow-modal);
  }
  .replace::backdrop {
    background: var(--overlay);
  }
</style>
