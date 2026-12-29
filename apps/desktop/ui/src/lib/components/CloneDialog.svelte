<script module lang="ts">
  class Shown {
    open = $state(false);
  }
  export const cloneDialog = new Shown();

  /** The name that a clone of `address` gets: its last part. */
  export function nameIn(address: string): string {
    const last = address.trim().replace(/[\\/]+$/, "").split(/[\\/:]/).pop() ?? "";
    let name = last.replace(/\.git$/i, "");
    try {
      name = decodeURIComponent(name);
    } catch {
      // A percent sign that stands for itself.
    }
    return name.replace(/[<>:"/\\|?*]/g, "");
  }
</script>

<script lang="ts">
  import { tick, untrack } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { friendlyMessage } from "../messages";
  import { howMany } from "../progress";
  import { route } from "../route.svelte";
  import { repo } from "../stores/repo.svelte";
  import { PROGRESS_EVERY_MS } from "../stores/sync.svelte";
  import { toasts } from "../stores/toast.svelte";
  import type { SyncProgress } from "../types";

  let dialog: HTMLDialogElement | undefined = $state();
  let first: HTMLInputElement | undefined = $state();
  let address = $state("");
  let folder = $state("");
  /** Where the new folder goes, until the person types a folder. */
  let parent = $state<string | null>(null);
  let step = $state<"ask" | "runs" | "failed">("ask");
  let cancelling = $state(false);
  let progress = $state.raw<SyncProgress | null>(null);
  let error = $state("");

  const name = $derived(folder.trim().replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "");
  const inside = (outer: string, inner: string) => (inner ? `${outer.replace(/[\\/]+$/, "")}\\${inner}` : "");

  $effect(() => {
    const open = cloneDialog.open;
    untrack(() => {
      if (open) {
        address = folder = error = "";
        step = "ask";
        const last = repo.recents.find((r) => r.exists)?.path;
        parent = last?.replace(/[\\/][^\\/]+[\\/]*$/, "") || null;
      }
      setOpen(dialog, open);
      if (open) void tick().then(() => first?.focus());
    });
  });

  function onAddress() {
    if (parent !== null) folder = inside(parent, nameIn(address));
  }

  async function choose() {
    try {
      const picked = await api.pickFolder("The new folder goes in here");
      if (!picked) return;
      parent = picked;
      folder = inside(picked, nameIn(address)) || inside(picked, "Repository");
    } catch (e) {
      toasts.error(e);
    }
  }

  function close() {
    if (step !== "runs") cloneDialog.open = false;
  }

  async function follow(isOver: () => boolean) {
    while (!isOver()) {
      await new Promise((done) => setTimeout(done, PROGRESS_EVERY_MS));
      if (isOver()) return;
      const now = await api.cloneProgress().catch(() => null);
      if (!isOver()) progress = now;
    }
  }

  async function clone(e: SubmitEvent) {
    e.preventDefault();
    if (step !== "ask" || !address.trim() || !folder.trim()) return;
    const path = folder.trim();
    let over = false;
    step = "runs";
    cancelling = false;
    progress = null;
    void follow(() => over);
    try {
      const { failed } = await api.cloneRepo(address.trim(), path);
      over = true;
      step = "ask";
      cloneDialog.open = false;
      if (failed) toasts.error({ kind: failed.kind, message: `The repository is there, but not all large files are: ${friendlyMessage(failed)}` });
      if (await repo.open(path)) route.go("changes");
    } catch (err) {
      over = true;
      const why = api.toApiError(err);
      if (cancelling && (why.kind === "cancelled" || why.kind === "interrupted")) {
        step = "ask";
        cloneDialog.open = false;
        toasts.info("Clone cancelled. Nothing was left on the disk.");
      } else {
        error = friendlyMessage(why);
        step = "failed";
      }
    }
  }

  async function stop() {
    cancelling = true;
    try {
      await api.cancelClone();
    } catch (e) {
      cancelling = false;
      toasts.error(e);
    }
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="clone-title"
  oncancel={(e) => {
    if (step === "runs") e.preventDefault();
  }}
  onclose={close}
>
  {#if step === "ask"}
    <form onsubmit={clone}>
      <h2 id="clone-title">Clone a repository</h2>
      <div class="field">
        <label for="clone-address">Address</label>
        <input id="clone-address" class="mono" dir="ltr" autocomplete="off" spellcheck="false" bind:this={first} bind:value={address} oninput={onAddress} />
      </div>
      <div class="field">
        <label for="clone-folder">Folder</label>
        <div class="with-button">
          <input id="clone-folder" class="mono" dir="ltr" autocomplete="off" spellcheck="false" bind:value={folder} oninput={() => (parent = null)} />
          <button type="button" onclick={() => void choose()}>Choose…</button>
        </div>
      </div>
      <p>If the server asks you to sign in, Git opens its own window for it.</p>
      <div class="actions">
        <button type="button" onclick={close}>Cancel</button>
        <button type="submit" class="go" disabled={!address.trim() || !folder.trim()}>Clone</button>
      </div>
    </form>
  {:else if step === "runs"}
    <h2 id="clone-title">Cloning <bdi>{name}</bdi></h2>
    <p>{progress ? howMany(progress) : "Asking the server…"}</p>
    <div class="bar" role="progressbar" aria-label="Clone" aria-valuemin="0" aria-valuemax="100" aria-valuenow={progress?.percent ?? undefined}>
      <i style:width={`${progress?.percent ?? 0}%`}></i>
    </div>
    <p>Cancel removes only the folder that this clone made.</p>
    <div class="actions">
      <button type="button" disabled={cancelling} onclick={() => void stop()}>{cancelling ? "Cancelling…" : "Cancel"}</button>
    </div>
  {:else}
    <h2 id="clone-title">The clone did not finish</h2>
    <p class="error" role="alert">{error}</p>
    <div class="actions">
      <button type="button" onclick={close}>Close</button>
      <button type="button" class="go" onclick={() => (step = "ask")}>Try again</button>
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
  label {
    display: block;
    margin: 0 0 4px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  input {
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
    padding: 7px 10px;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
  }
  .field {
    margin: 0 0 14px;
  }
  .with-button {
    display: flex;
    gap: 8px;
  }
  .with-button button {
    flex: none;
  }
  .bar {
    height: 6px;
    margin: 0 0 14px;
    overflow: hidden;
    background: var(--bg-3);
    border-radius: 3px;
  }
  .bar i {
    display: block;
    height: 100%;
    background: var(--volt);
  }
  .mono {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
</style>
