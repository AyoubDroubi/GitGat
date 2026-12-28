<script lang="ts">
  import type { Snippet } from "svelte";
  import { commitLabel } from "../format";
  import { Draft } from "../stores/drafts.svelte";

  let {
    stagedCount,
    branch,
    busy = false,
    blocked = null,
    oncommit,
    status,
    draft = new Draft(),
    finish = null,
  }: {
    stagedCount: number;
    branch: string | null;
    busy?: boolean;
    /** Why nothing can be committed now (the button title). */
    blocked?: string | null;
    /** Receives the full message; resolve `true` to clear the fields. */
    oncommit: (message: string) => Promise<boolean> | boolean | void;
    /** Optional line above the button (lock summary later). */
    status?: Snippet;
    /** The text so far. It outlives this component. */
    draft?: Draft;
    /** The commit finishes something: the words of the button. It needs no staged file. */
    finish?: string | null;
  } = $props();

  let summaryInput: HTMLInputElement | undefined = $state();
  let descriptionInput: HTMLTextAreaElement | undefined = $state();

  const something = $derived(stagedCount > 0 || finish !== null);
  const canCommit = $derived(something && draft.summary.trim().length > 0 && !busy && !blocked);
  const label = $derived(finish ?? commitLabel(stagedCount, branch));

  async function submit() {
    if (!something || busy || blocked) return;
    // Another repository may be open when the answer comes.
    const sent = draft;
    if (!sent.summary.trim()) {
      summaryInput?.focus();
      return;
    }
    const body = sent.description.trim();
    const message = body ? `${sent.summary.trim()}\n\n${body}` : sent.summary.trim();
    const ok = await oncommit(message);
    if (ok) sent.clear();
  }

  /** Enter would submit the form: a commit after half a sentence, with no way back. */
  function onSummaryKeydown(e: KeyboardEvent) {
    // With isComposing the key only ends the word of an input method.
    if (e.key !== "Enter" || e.isComposing || e.ctrlKey || e.metaKey) return;
    e.preventDefault();
    descriptionInput?.focus();
  }

  function onWindowKeydown(e: KeyboardEvent) {
    // A modal (e.g. the discard confirmation) or a handler that already took
    // the key wins: never commit behind a dialog.
    if (e.defaultPrevented || document.querySelector("dialog[open]")) return;
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey) {
      e.preventDefault();
      void submit();
    }
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<form
  class="box"
  aria-label="Commit"
  oninput={() => draft.typed()}
  onsubmit={(e) => {
    e.preventDefault();
    void submit();
  }}
>
  <label class="field">
    <span class="field-label">Summary</span>
    <input
      bind:this={summaryInput}
      bind:value={draft.summary}
      onkeydown={onSummaryKeydown}
      dir="auto"
      required
      autocomplete="off"
      spellcheck="true"
      placeholder="Describe the change"
    />
  </label>
  <label class="field">
    <span class="field-label">Description</span>
    <textarea bind:this={descriptionInput} bind:value={draft.description} dir="auto" rows="2" placeholder="Optional"></textarea>
  </label>
  {@render status?.()}
  <button type="submit" class="commit" disabled={!canCommit} title={blocked}>
    {busy ? "Committing…" : label}
    {#if !busy}<kbd aria-hidden="true">Ctrl Enter</kbd>{/if}
  </button>
</form>

<style>
  .box {
    margin: 12px;
    padding: 12px;
    background: var(--bg-2);
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    display: flex;
    flex-direction: column;
    gap: 10px;
    flex: none;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .field-label {
    font-size: var(--fs-xs);
    color: var(--fg-2);
    font-weight: 600;
  }
  input,
  textarea {
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 9px 10px;
    color: var(--fg-0);
    resize: none;
  }
  input::placeholder,
  textarea::placeholder {
    color: var(--fg-2);
  }
  /* A short window needs the height for the list. */
  @media (max-height: 760px) {
    textarea:not(:focus) {
      height: calc(1lh + 20px);
    }
  }
  .commit {
    background: var(--grad-volt) border-box;
    border: 0;
    border-radius: var(--r-sm);
    padding: 10px;
    color: var(--volt-ink);
    font-weight: 700;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .commit kbd {
    margin-inline-start: 6px;
    font-family: var(--font-ui);
    font-size: var(--fs-xs);
    font-weight: 500;
  }
  .commit:hover:not(:disabled) {
    filter: brightness(1.07);
  }
  .commit:disabled {
    background: var(--bg-3);
    color: var(--fg-2);
    cursor: not-allowed;
  }
</style>
