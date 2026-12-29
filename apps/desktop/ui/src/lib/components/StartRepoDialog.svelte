<script lang="ts">
  import { tick, untrack } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { friendlyMessage } from "../messages";
  import { route } from "../route.svelte";
  import { repo } from "../stores/repo.svelte";
  import type { Startable } from "../types";

  let dialog: HTMLDialogElement | undefined = $state();
  let cancel: HTMLButtonElement | undefined = $state();
  /** What the dialog shows: stays while it closes. */
  let shown = $state.raw<{ path: string; found: Startable } | null>(null);
  let leaveOut = $state(true);
  let protect = $state(true);
  let working = $state(false);
  let error = $state<string | null>(null);

  $effect(() => {
    const next = repo.startable;
    untrack(() => {
      if (next) {
        shown = next;
        leaveOut = protect = true;
        error = null;
      }
      setOpen(dialog, next !== null);
      if (next) void tick().then(() => cancel?.focus());
    });
  });

  function close() {
    if (!working) repo.startable = null;
  }

  async function start(e: SubmitEvent) {
    e.preventDefault();
    if (working || !shown) return;
    const { path, found } = shown;
    working = true;
    error = null;
    try {
      await api.startRepo(path, leaveOut && !found.hasIgnore, protect && !found.hasAttributes);
      repo.startable = null;
      if (await repo.open(path)) route.go("changes");
    } catch (err) {
      error = friendlyMessage(api.toApiError(err));
    } finally {
      working = false;
    }
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="start-title"
  oncancel={(e) => {
    if (working) e.preventDefault();
  }}
  onclose={close}
>
  {#if shown}
    <form onsubmit={start}>
      <h2 id="start-title">Start a repository here?</h2>
      <p><bdi class="mono" dir="ltr">{shown.path}</bdi> is an Unreal project without Git.</p>
      <ul>
        <li>
          <label>
            <input type="checkbox" bind:checked={leaveOut} disabled={shown.found.hasIgnore} />
            <span>
              Leave out what Unreal makes itself
              <small>{shown.found.hasIgnore ? "There is a .gitignore already. It stays as it is." : "Writes .gitignore"}</small>
            </span>
          </label>
        </li>
        <li>
          <label>
            <input type="checkbox" bind:checked={protect} disabled={shown.found.hasAttributes} />
            <span>
              Protect assets and maps with Git LFS
              <small
                >{shown.found.hasAttributes
                  ? "There is a .gitattributes already. It stays as it is."
                  : "Writes .gitattributes. Now is the only moment when this costs nothing."}</small
              >
            </span>
          </label>
        </li>
      </ul>
      <p>Nothing is committed and nothing is sent. The files appear in Changes and you decide.</p>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="actions">
        <button type="button" bind:this={cancel} disabled={working} onclick={close}>Cancel</button>
        <button type="submit" class="go" disabled={working}>{working ? "Starting…" : "Start repository"}</button>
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
