<script lang="ts">
  import { tick } from "svelte";
  import * as api from "../api";
  import { setOpen } from "../dialog";
  import { friendlyMessage } from "../messages";
  import { openFile } from "../outside";
  import { repo } from "../stores/repo.svelte";
  import type { FreshCopy } from "../types";

  let dialog: HTMLDialogElement | undefined = $state();
  let close: HTMLButtonElement | undefined = $state();
  let found = $state.raw<FreshCopy | null>(null);
  let error = $state<string | null>(null);
  let asked = 0;

  const count = (n: number) => (n === 1 ? "1 file" : `${n.toLocaleString("en")} files`);
  /** A list outside the repository belongs to this computer; its path may hold a name. */
  const isOurs = (source: string) => !/^([a-z]:|\/|~|\.git\/)/i.test(source);

  export async function open(): Promise<void> {
    const mine = ++asked;
    found = error = null;
    setOpen(dialog, true);
    await tick();
    close?.focus();
    try {
      const next = await api.freshCopy();
      if (mine === asked) found = next;
    } catch (e) {
      if (mine === asked) error = friendlyMessage(api.toApiError(e));
    }
  }

  function shut() {
    asked++;
    setOpen(dialog, false);
  }

  // What was found in one repository says nothing about another.
  $effect(() => {
    void repo.opened;
    shut();
  });
</script>

<dialog bind:this={dialog} aria-labelledby="fresh-title" onclose={shut}>
  <h2 id="fresh-title">What would a fresh copy lack?</h2>
  {#if error}
    <p class="error" role="alert">{error}</p>
  {:else if !found}
    <p aria-live="polite">Looking at the ignored files…</p>
  {:else if found.assetCount === 0 && found.plugins.length === 0}
    <p>Nothing that Gate knows of: no ignored assets in Content, and no built files of plugins.</p>
  {:else}
    <p>
      These files are on your computer and ignored, so a teammate who clones the project does not get them. Some of them may
      be needed.
    </p>
    {#if found.assetCount > 0}
      <h3>Assets in Content</h3>
      <ul>
        {#each found.assets as a (a.path)}
          <li>
            <bdi class="mono" dir="ltr">{a.path}</bdi>
            <span>Ignored by line {a.line} of {#if isOurs(a.source)}<bdi dir="ltr">{a.source}</bdi>{:else}a list only on this computer{/if}</span>
          </li>
        {/each}
        {#if found.assetCount > found.assets.length}<li>and {(found.assetCount - found.assets.length).toLocaleString("en")} more</li>{/if}
      </ul>
    {/if}
    {#if found.plugins.length > 0}
      <h3>Built files of plugins</h3>
      <ul>
        {#each found.plugins as p (p.path)}
          <li><bdi class="mono" dir="ltr">{p.path}</bdi><span>{count(p.files)}. Needed by people without Visual Studio</span></li>
        {/each}
      </ul>
    {/if}
  {/if}
  <div class="actions">
    <button type="button" bind:this={close} onclick={shut}>Close</button>
    {#if found && found.assetCount > 0}
      <button type="button" onclick={() => void openFile(".gitignore")}>Open <bdi dir="ltr">.gitignore</bdi></button>
    {/if}
  </div>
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
    max-height: 260px;
    overflow: auto;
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
  .mono {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
</style>
