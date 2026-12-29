<script lang="ts">
  import { exactTime, relativeTime, splitPath } from "../format";
  import { route } from "../route.svelte";
  import { elsewhere } from "../stores/elsewhere.svelte";
  import { finder } from "../stores/finder.svelte";

  /** More than this is not drawn at once. */
  const MOST = 200;

  let dialog: HTMLDialogElement | undefined = $state();
  let first: HTMLButtonElement | undefined = $state();
  const files = $derived(elsewhere.asked);
  const one = $derived(files.length === 1 ? files[0] : null);

  $effect(() => {
    if (!dialog) return;
    if (files.length > 0 && !dialog.open) {
      if (typeof dialog.showModal === "function") dialog.showModal();
      else dialog.setAttribute("open", "");
      first?.focus();
    } else if (files.length === 0 && dialog.open) {
      if (typeof dialog.close === "function") dialog.close();
      else dialog.removeAttribute("open");
    }
  });

  function show(commit: string) {
    elsewhere.reply(false);
    void finder.openCommit(commit);
    route.go("history");
  }
</script>

<dialog bind:this={dialog} class="older" aria-labelledby="older-title" onclose={() => files.length > 0 && elsewhere.reply(false)}>
  {#if one}
    <h2 id="older-title">Your copy of this asset is older</h2>
    <p>
      <bdi>{one.author}</bdi> changed <bdi dir="ltr" title={one.path}>{splitPath(one.path).name}</bdi> on <bdi>{one.branch}</bdi>
      <span title={exactTime(one.time)}>{relativeTime(one.time)}</span>. If you commit yours, one of the two has to be done again.
    </p>
  {:else if files.length > 1}
    <h2 id="older-title">Your copies of {files.length} assets are older</h2>
    <p>They were changed on <bdi>{files[0].branch}</bdi>. If you commit yours, one of the two has to be done again.</p>
    <ul>
      {#each files.slice(0, MOST) as f (f.path)}
        <li>
          <bdi class="mono" dir="ltr">{f.path}</bdi>
          <span title={exactTime(f.time)}><bdi>{f.author}</bdi> · {relativeTime(f.time)}</span>
        </li>
      {/each}
      {#if files.length > MOST}<li><span>and {files.length - MOST} more</span></li>{/if}
    </ul>
  {/if}
  <div class="actions">
    <button type="button" bind:this={first} onclick={() => elsewhere.reply(false)}>Cancel</button>
    {#if one}<button type="button" onclick={() => show(one.commit)}>Show the change</button>{/if}
    <button type="button" onclick={() => elsewhere.reply(true)}>Stage anyway</button>
  </div>
</dialog>

<style>
  .older {
    box-sizing: border-box;
    width: min(540px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .older::backdrop {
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
  ul {
    list-style: none;
    margin: 0 0 14px;
    padding: 2px 12px;
    max-height: 200px;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--bg-0);
  }
  li {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 14px;
    padding: 7px 0;
    border-top: 1px solid var(--line);
  }
  li:first-child {
    border-top: 0;
  }
  li > .mono {
    min-width: 0;
    overflow-wrap: anywhere;
    font-size: var(--fs-sm);
  }
  li > span {
    flex: none;
    max-width: 45%;
    overflow-wrap: anywhere;
    color: var(--fg-2);
    font-size: var(--fs-xs);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .actions button {
    padding: 6px 12px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  .actions button:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .actions button:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
</style>
