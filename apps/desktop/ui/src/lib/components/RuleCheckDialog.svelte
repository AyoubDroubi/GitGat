<script lang="ts">
  import { tick } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { friendlyMessage } from "../messages";
  import { openFile } from "../outside";
  import { repo } from "../stores/repo.svelte";
  import type { RemovedRule, RuleCheck, RuleFault } from "../types";

  let { onremoved }: { onremoved: (line: number, removed: RemovedRule) => void } = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  let close: HTMLButtonElement | undefined = $state();
  let found = $state.raw<RuleCheck | null>(null);
  let error = $state<string | null>(null);
  let removing = $state(false);
  /** Closed, it holds no words that a search on the screen would find. */
  let opened = $state(false);
  let asked = 0;

  const SHOWN = 100;

  export async function open(): Promise<void> {
    const mine = ++asked;
    found = error = null;
    opened = true;
    setOpen(dialog, true);
    await tick();
    close?.focus();
    try {
      const next = await api.checkRules();
      if (mine === asked) found = next;
    } catch (e) {
      if (mine === asked) error = friendlyMessage(api.toApiError(e));
    }
  }

  function shut() {
    asked++;
    opened = false;
    setOpen(dialog, false);
  }

  // What was found in one repository says nothing about another.
  $effect(() => {
    void repo.opened;
    shut();
  });

  function why(f: RuleFault): string {
    if (f.kind === "same") return `The same as line ${f.asLine}.`;
    if (f.kind === "cancelled") return `Cancelled by line ${f.by}, ${f.with}.`;
    return `Can’t work: the folder ${f.folder} itself is ignored.`;
  }

  /** Only a line that is there twice can go without changing what is hidden. */
  const extra = $derived(found?.faults.find((f) => f.kind === "same") ?? null);

  async function remove() {
    if (!extra || removing) return;
    const here = repo.here();
    const { line, rule } = extra;
    removing = true;
    error = null;
    try {
      const removed = await api.removeRule(line, rule);
      if (!here.isOpen()) return;
      shut();
      onremoved(line, removed);
    } catch (e) {
      if (here.isOpen() && dialog?.open) error = friendlyMessage(api.toApiError(e));
      else here.failed(e);
    } finally {
      removing = false;
    }
  }
</script>

<dialog bind:this={dialog} aria-labelledby="check-title" onclose={shut}>
  {#if opened}
    <h2 id="check-title">Check the rules in <bdi dir="ltr">.gitignore</bdi></h2>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    {#if found}
      <p>
        {#if found.faults.length === 0}
          {found.rules === 1 ? "The rule does" : `All ${found.rules} rules do`} what {found.rules === 1 ? "it says" : "they say"}.
        {:else}
          {found.faults.length} of {found.rules} {found.rules === 1 ? "rule" : "rules"} {found.faults.length === 1 ? "does" : "do"} not do what {found.faults.length === 1 ? "it seems" : "they seem"} to.
        {/if}
      </p>
      {#if found.faults.length > 0}
        <ul>
          {#each found.faults.slice(0, SHOWN) as f (f.line)}
            <li><b>Line {f.line} · <bdi class="mono" dir="ltr">{f.rule}</bdi></b><span>{why(f)}</span></li>
          {/each}
          {#if found.faults.length > SHOWN}<li>and {found.faults.length - SHOWN} more</li>{/if}
        </ul>
      {/if}
      {#if found.idle.length > 0}
        <h3>Match nothing now, which is no mistake</h3>
        <pre dir="ltr">{found.idle.slice(0, SHOWN).join("\n")}</pre>
      {/if}
    {:else if !error}
      <p aria-live="polite">Asking Git about every rule…</p>
    {/if}
    <div class="actions">
      <button type="button" bind:this={close} onclick={shut}>Close</button>
      <button type="button" onclick={() => void openFile(".gitignore")}>Open <bdi dir="ltr">.gitignore</bdi></button>
      {#if extra}
        <button type="button" class="go" disabled={removing} onclick={() => void remove()}>{removing ? "Removing…" : `Remove line ${extra.line}`}</button>
      {/if}
    </div>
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
  ul {
    margin: 0 0 14px;
    padding: 0;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  li {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 9px 12px;
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  li span {
    color: var(--fg-1);
    font-size: var(--fs-sm);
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
  .go,
  .go:hover:not(:disabled) {
    background: var(--grad-volt);
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 600;
  }
  .mono {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
</style>
