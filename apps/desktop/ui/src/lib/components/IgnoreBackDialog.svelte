<script lang="ts">
  import { firstClick } from "../clicks";
  import { openFile } from "../outside";
  import { changes } from "../stores/changes.svelte";

  let dialog: HTMLDialogElement | undefined = $state();
  let closeButton: HTMLButtonElement | undefined = $state();

  const back = $derived(changes.shownAgain);
  /** Gate opens files of the repository only. */
  const canOpen = $derived(back !== null && /(^|\/)\.gitignore$/.test(back.by.source) && !/^([a-z]:|\/)/i.test(back.by.source));

  function close() {
    if (!dialog?.open) return;
    if (typeof dialog.close === "function") dialog.close();
    else dialog.removeAttribute("open");
    changes.shownAgain = null;
  }

  $effect(() => {
    if (!dialog) return;
    if (!back) close();
    else if (!dialog.open) {
      if (typeof dialog.showModal === "function") dialog.showModal();
      else dialog.setAttribute("open", "");
      closeButton?.focus();
    }
  });

  function undo() {
    const undoIt = back?.undo;
    close();
    undoIt?.();
  }

  function open() {
    const source = back?.by.source;
    close();
    if (source) void openFile(source);
  }
</script>

<dialog id="ignore-back" bind:this={dialog} aria-labelledby="ignore-back-title" onclose={() => (changes.shownAgain = null)}>
  <h2 id="ignore-back-title">The rule was added, but the file still shows</h2>
  <p>
    Line {back?.by.line} of <bdi class="mono" dir="ltr">{back?.by.source}</bdi>,
    <bdi class="mono" dir="ltr">{back?.by.pattern}</bdi>, brings it back.
  </p>
  <div class="actions">
    {#if back?.undo}<button type="button" onclick={firstClick(undo)}>Undo</button>{/if}
    {#if canOpen}<button type="button" onclick={firstClick(open)}>Open .gitignore</button>{/if}
    <button type="button" bind:this={closeButton} onclick={close}>Close</button>
  </div>
</dialog>

<style>
  dialog {
    box-sizing: border-box;
    width: min(480px, calc(100vw - 48px));
    padding: 20px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    background: var(--bg-1);
    color: var(--fg-0);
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
    margin: 0 0 16px;
    color: var(--fg-1);
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  button {
    padding: 6px 12px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    background: var(--bg-3);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  button:hover {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
</style>
