<script lang="ts">
  import { tick, untrack } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { friendlyMessage } from "../messages";
  import { openFile } from "../outside";
  import { ignored } from "../stores/ignored.svelte";
  import type { IgnoredRow, IgnoreRule } from "../types";

  let dialog: HTMLDialogElement | undefined = $state();
  let close: HTMLButtonElement | undefined = $state();
  /** What the dialog shows: stays while it closes. */
  let shown = $state.raw<IgnoredRow | null>(null);
  let rule = $state.raw<IgnoreRule | null>(null);
  let answered = $state(false);
  let error = $state<string | null>(null);

  $effect(() => {
    const next = ignored.asked;
    untrack(() => {
      if (next) {
        shown = next;
        rule = error = null;
        answered = false;
        void ask(next);
      }
      setOpen(dialog, next !== null);
      if (next) void tick().then(() => close?.focus());
    });
  });

  async function ask(row: IgnoredRow) {
    try {
      const answer = await api.whyIgnored(row.example);
      if (shown === row) rule = answer.rule;
    } catch (e) {
      if (shown === row) error = friendlyMessage(api.toApiError(e));
    } finally {
      if (shown === row) answered = true;
    }
  }

  /** A list outside the repository belongs to this computer; its path may hold a name. */
  const isOurs = $derived(rule !== null && !/^([a-z]:|\/|~|\.git\/)/i.test(rule.source));
  /** `Saved/` hides every folder of that name, `/Saved/` only the one beside the file. */
  const wide = $derived(rule && /^[\w-]+\/$/.test(rule.pattern) ? rule.pattern : null);
</script>

<dialog bind:this={dialog} aria-labelledby="why-title" onclose={() => (ignored.asked = null)}>
  {#if shown}
    <h2 id="why-title">Why is this ignored?</h2>
    {#if error}
      <p class="error" role="alert">{error}</p>
    {:else if !answered}
      <p>Asking Git…</p>
    {:else if rule}
      <p>
        Line {rule.line} of {#if isOurs}<bdi class="mono" dir="ltr">{rule.source}</bdi>{:else}a list only on this computer{/if}
        hides <bdi class="mono" dir="ltr">{shown.example}</bdi>:
      </p>
      <pre dir="ltr">{rule.pattern}</pre>
      {#if wide}
        <p>
          It hides every folder with this name. <bdi class="mono" dir="ltr">/{wide}</bdi> would mean only the folder beside
          the file with the rule.
        </p>
      {/if}
    {:else}
      <p>No rule hides it any more.</p>
    {/if}
    <div class="actions">
      <button type="button" bind:this={close} onclick={() => (ignored.asked = null)}>Close</button>
      {#if rule && isOurs}
        <button
          type="button"
          class="go"
          onclick={() => {
            const source = rule!.source;
            ignored.asked = null;
            void openFile(source);
          }}>Open <bdi dir="ltr">{rule.source}</bdi></button
        >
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
  pre {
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
