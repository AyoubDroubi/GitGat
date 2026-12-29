<script lang="ts">
  import { untrack } from "svelte";
  import { setOpen } from "../dialog";
  import type { LicenceId } from "../types";

  let {
    open,
    onclose,
    onchoose,
  }: {
    open: boolean;
    onclose: () => void;
    onchoose: (licence: { id: LicenceId; year: number; holder: string }) => void;
  } = $props();

  const LICENCES: { id: LicenceId | "none"; name: string; what: string }[] = [
    { id: "none", name: "No licence", what: "Keep it as it is. Normal for a private project." },
    { id: "mit", name: "MIT", what: "Others may use, change and sell it, as long as your name stays." },
    { id: "apache2", name: "Apache 2.0", what: "Like MIT, and it also covers patents." },
    { id: "gpl3", name: "GPL 3.0", what: "Others may use it. Who passes it on must share the source under the same licence." },
  ];

  let dialog: HTMLDialogElement | undefined = $state();
  let chosen = $state<LicenceId | "none">("none");
  let holder = $state("");

  $effect(() => {
    const show = open;
    untrack(() => {
      if (show) {
        chosen = "none";
        holder = "";
      }
      setOpen(dialog, show);
    });
  });

  function go(e: SubmitEvent) {
    e.preventDefault();
    if (chosen === "none") onclose();
    else onchoose({ id: chosen, year: new Date().getFullYear(), holder: holder.trim() });
  }
</script>

<dialog bind:this={dialog} class="licence" aria-labelledby="licence-title" {onclose}>
  <form onsubmit={go}>
    <h2 id="licence-title">Choose a licence</h2>
    <p>
      A licence says what others may do with your work. Without one, nobody else may copy or change it. This is your
      decision: Gate does not recommend one.
    </p>
    <div class="list" role="radiogroup" aria-labelledby="licence-title">
      {#each LICENCES as l (l.id)}
        <label class={[chosen === l.id && "on"]}>
          <input type="radio" name="licence" value={l.id} bind:group={chosen} />
          <span>{l.name}<small>{l.what}</small></span>
        </label>
      {/each}
    </div>
    {#if chosen === "mit"}
      <label class="holder" for="licence-holder">Who owns the work</label>
      <input id="licence-holder" class="name" dir="auto" autocomplete="off" bind:value={holder} />
    {/if}
    <div class="actions">
      <button type="button" onclick={onclose}>Cancel</button>
      <button type="submit" class="go" disabled={chosen === "mit" && !holder.trim()}>
        {chosen === "none" ? "Keep it without" : "Continue"}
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
  small {
    display: block;
    color: var(--fg-1);
    font-size: var(--fs-sm);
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
  .list {
    display: grid;
    gap: 8px;
    margin-bottom: 14px;
  }
  .list label {
    display: flex;
    gap: 10px;
    padding: 10px 12px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    font-weight: 600;
  }
  /* Not stretched by the two lines beside it: the focus ring follows the box. */
  .list input {
    flex: none;
    align-self: flex-start;
    margin-top: 3px;
  }
  .list label.on {
    border-color: var(--volt-text);
  }
  small {
    font-weight: 400;
  }
  .holder {
    display: block;
    margin-bottom: 5px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  .name {
    box-sizing: border-box;
    width: 100%;
    height: 32px;
    margin-bottom: 14px;
    padding: 0 10px;
    border: 1px solid var(--line-3);
    border-radius: var(--r-sm);
    background: var(--bg-0);
    color: var(--fg-0);
  }
</style>
