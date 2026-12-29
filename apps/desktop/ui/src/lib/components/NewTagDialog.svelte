<script lang="ts">
  import { tick } from "svelte";
  import { branchNameOf } from "../branchName";
  import { shortId } from "../format";
  import { repo } from "../stores/repo.svelte";
  import { tags } from "../stores/tags.svelte";
  import { toasts } from "../stores/toast.svelte";
  import type { HistoryRow } from "../types";

  let dialog: HTMLDialogElement | undefined = $state();
  let input: HTMLInputElement | undefined = $state();
  let at = $state.raw<Pick<HistoryRow, "id" | "summary"> | null>(null);
  let name = $state("");
  let message = $state("");
  let error = $state<string | null>(null);
  /** What Git takes of the typed name. */
  const taken = $derived(branchNameOf(name));

  export async function ask(row: Pick<HistoryRow, "id" | "summary">): Promise<void> {
    at = row;
    name = "";
    message = "";
    error = null;
    await tick();
    if (typeof dialog?.showModal === "function") dialog.showModal();
    else dialog?.setAttribute("open", "");
    input?.focus();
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

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!at || tags.busy) return;
    if (!taken) {
      error = "Enter a tag name.";
      return;
    }
    const wanted = taken;
    const problem = await tags.create(wanted, at.id, message.trim());
    if (problem === null) close();
    else if (dialog?.open) {
      error = problem;
      input?.focus();
    } else toasts.error({ kind: "git", message: `The tag ${wanted} was not made. ${problem}` });
  }
</script>

<dialog bind:this={dialog} aria-labelledby="new-tag-title">
  {#if at}
    <form onsubmit={(e) => void submit(e)} novalidate>
      <h2 id="new-tag-title">New tag</h2>
      <p>At <bdi>{at.summary}</bdi>, {shortId(at.id)}. It stays on this computer until you push it.</p>
      <label>
        <span>Tag name</span>
        <input
          bind:this={input}
          bind:value={name}
          class="mono"
          autocomplete="off"
          spellcheck="false"
          aria-invalid={error ? "true" : undefined}
          aria-describedby={error ? "new-tag-error" : undefined}
        />
      </label>
      {#if error}<p id="new-tag-error" class="error" role="alert">{error}</p>{/if}
      {#if taken !== "" && taken !== name.trim()}<p>Will be named <bdi class="mono">{taken}</bdi></p>{/if}
      <label>
        <span>Message, if you want one</span>
        <textarea bind:value={message} rows="3" dir="auto"></textarea>
      </label>
      <div class="actions">
        <button type="button" onclick={close}>{tags.busy ? "Close" : "Cancel"}</button>
        <button type="submit" class="go" disabled={tags.busy}>Make the tag</button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog {
    box-sizing: border-box;
    width: min(480px, calc(100vw - 48px));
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
    overflow-wrap: anywhere;
  }
  .error {
    margin: 0 0 8px;
    padding: 6px 10px;
    border-radius: var(--r-sm);
    background: var(--err-soft);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 14px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  input,
  textarea {
    padding: 8px 10px;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
  }
  textarea {
    resize: vertical;
    font: inherit;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  button {
    padding: 7px 14px;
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
  .go {
    background: var(--grad-volt) border-box;
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 700;
  }
  .go:hover:not(:disabled) {
    background: var(--grad-volt) border-box;
    border-color: transparent;
    filter: brightness(1.07);
  }
  button:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
    border-color: var(--line-2);
  }
</style>
