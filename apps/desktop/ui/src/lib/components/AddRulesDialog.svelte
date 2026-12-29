<script lang="ts">
  import { tick, untrack } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { friendlyMessage } from "../messages";
  import { repo } from "../stores/repo.svelte";

  let {
    rules,
    onclose,
    onadded,
  }: {
    /** The rules to choose from; null while the dialog is closed. */
    rules: string[] | null;
    onclose: () => void;
    /** `added` is the text that Undo takes back. */
    onadded: (count: number, added: string) => void;
  } = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  let cancel: HTMLButtonElement | undefined = $state();
  /** What the dialog shows: stays while it closes. */
  let shown = $state<string[]>([]);
  let chosen = $state<string[]>([]);
  /** How many new files each rule hides. */
  let hides = $state<Record<string, number>>({});
  let writing = $state(false);
  let error = $state<string | null>(null);
  let asked = 0;

  /** People without Visual Studio need the built files of the project. */
  const isPrograms = (rule: string) => rule.endsWith("/Binaries/");
  /** It hides nothing: it takes something out of the rules before it. */
  const keeps = (rule: string) => rule.startsWith("!");
  const inOrder = $derived(shown.filter((r) => chosen.includes(r)));

  $effect(() => {
    const next = rules;
    untrack(() => {
      if (next) {
        shown = [...next];
        chosen = next.filter((r) => !isPrograms(r));
        hides = {};
        error = null;
        void count(next.filter((r) => !keeps(r)));
      } else asked++;
      setOpen(dialog, next !== null);
      // The buttons are drawn only now that there are rules.
      if (next) void tick().then(() => cancel?.focus());
    });
  });

  /** One after another: each asks git to walk through the folder. */
  async function count(list: string[]) {
    const mine = ++asked;
    for (const rule of list) {
      try {
        const met = await api.previewRules(rule);
        if (mine !== asked) return;
        hides[rule] = met.hidden.total;
      } catch {
        // Only a help: the rule can be added without it.
        if (mine !== asked) return;
      }
    }
  }

  async function add(e: SubmitEvent) {
    e.preventDefault();
    if (writing || inOrder.length === 0) return;
    const here = repo.here();
    const wanted = $state.snapshot(inOrder);
    writing = true;
    error = null;
    try {
      const added = await api.addRules(wanted);
      // Another program can have written some of them meanwhile.
      const lines = added.split(/\r?\n/).filter(Boolean).length;
      if (here.isOpen()) onadded(lines, added);
    } catch (err) {
      // In a closed dialog nobody would see it.
      if (here.isOpen() && rules) error = friendlyMessage(api.toApiError(err));
      else here.failed(err);
    } finally {
      writing = false;
    }
  }

  const files = (n: number) => (n === 1 ? "1 new file" : `${n.toLocaleString("en")} new files`);
</script>

<dialog bind:this={dialog} class="rules" aria-labelledby="rules-title" {onclose}>
  {#if shown.length > 0}
    <form onsubmit={add}>
      <h2 id="rules-title">Add rules to <bdi dir="ltr">.gitignore</bdi></h2>
      <p>Your own lines and their order stay as they are. The new ones go to the end. Nothing is committed.</p>
      <ul>
        {#each shown as rule (rule)}
          <li>
            <label>
              <input type="checkbox" value={rule} bind:group={chosen} />
              <span>
                <bdi class="mono" dir="ltr">{rule}</bdi>
                <small>
                  {#if keeps(rule)}
                    Keeps this visible. Without it, the rules above it can hide it.
                  {:else}
                    {hides[rule] === undefined ? "Counting…" : `Hides ${files(hides[rule])}.`}
                  {/if}
                  {#if isPrograms(rule)}People without Visual Studio then need the built files another way.{/if}
                </small>
              </span>
            </label>
          </li>
        {/each}
      </ul>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="actions">
        <button type="button" bind:this={cancel} onclick={onclose}>{writing ? "Close" : "Cancel"}</button>
        <button type="submit" class="go" disabled={writing || inOrder.length === 0}>
          {writing ? "Adding…" : inOrder.length === 1 ? "Add 1 rule" : `Add ${inOrder.length} rules`}
        </button>
      </div>
    </form>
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
  small {
    display: block;
    color: var(--fg-1);
    font-size: var(--fs-sm);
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
  ul {
    max-height: 320px;
    margin: 0 0 14px;
    padding: 0;
    overflow: auto;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  label {
    display: flex;
    gap: 10px;
    padding: 9px 12px;
  }
  .mono {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
</style>
