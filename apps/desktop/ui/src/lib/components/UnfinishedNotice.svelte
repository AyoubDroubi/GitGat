<script lang="ts">
  import { isRestorable, leftOverAdvice } from "../messages";
  import { splitPath } from "../format";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";
  import { toasts } from "../stores/toast.svelte";
  import Icon from "./Icon.svelte";

  /** `onrestore` gets the files that can be restored without losing anything. */
  let { onrestore }: { onrestore: (paths: string[]) => void } = $props();

  const unfinished = $derived(changes.view?.unfinished ?? null);
  const files = $derived(unfinished?.files ?? []);
  const staged = $derived(new Set((changes.view?.entries ?? []).filter((e) => e.staged !== null).map((e) => e.path)));
  const one = $derived(files.length === 1);
  const restorable = $derived(files.filter((f) => isRestorable(f) && !staged.has(f.path)).map((f) => f.path));

  /** In the order to do them. A staged file has to be unstaged before anything else. */
  const steps = $derived.by(() => {
    const inIndex = files.filter((f) => staged.has(f.path));
    const out: string[] = [];
    if (inIndex.length === 1) out.push(`Unstage 1 file first: ${splitPath(inIndex[0].path).name}.`);
    else if (inIndex.length > 1) out.push(`Unstage ${inIndex.length} files first.`);
    for (const step of leftOverAdvice(files.filter((f) => !staged.has(f.path)))) {
      const held = restorable.length === 1 ? "it" : "one of them";
      out.push(step.startsWith("Restore ") ? `${step} If another program has ${held} open, close it there first.` : step);
    }
    return out;
  });

  // This notice says it all from here on: the toast about the same files goes.
  let arrived = true;
  $effect(() => {
    if (changes.view?.unfinished || changes.view?.unfinishedError) toasts.noticeShown(arrived);
    arrived = false;
  });
</script>

{#if unfinished}
  <div class="notice" role="status" aria-label="Unfinished {unfinished.operation}">
    <Icon name="alert" size={16} />
    <div class="text">
      <strong>
        A {unfinished.operation} did not finish{#if files.length > 0}: {files.length}
          {one ? "file is" : "files are"} not in place{/if}
      </strong>
      {#if unfinished.indexLockLeft}
        <span>
          It left the file index.lock in the .git folder of <bdi class="mono" dir="ltr">{repo.summary?.root}</bdi>. Until
          that is gone, git can't stage, commit, pull or switch. If no other git program is running, delete it.
        </span>
        <button type="button" class="action" disabled={changes.loading} onclick={() => void changes.refresh()}>
          Check again
        </button>
      {/if}
      {#if files.length > 0}<span>
        {one ? "It is marked below. Committing it" : "They are marked below. Committing them"} would undo or repeat somebody's
        work.
      </span>
        {#if steps.length === 1}<span>{steps[0]}</span>{:else if steps.length > 1}
          <ol>
            {#each steps as step (step)}<li>{step}</li>{/each}
          </ol>
        {/if}
      {/if}
      {#if restorable.length > 0}
        <button type="button" class="action" disabled={changes.busy || changes.gitLocked} onclick={() => onrestore(restorable)}>
          Restore {restorable.length === 1 ? "1 file" : `${restorable.length} files`}…
        </button>
      {/if}
    </div>
  </div>
{:else if changes.view?.unfinishedError}
  <div class="notice" role="status" aria-label="Unfinished operation">
    <Icon name="alert" size={16} />
    <div class="text">
      <strong>A switch or pull may not have finished</strong>
      <span>
        Barrage Gate can't tell which files it left. Look at each file before you commit it.
        ({changes.view.unfinishedError})
      </span>
    </div>
  </div>
{/if}

<style>
  .notice {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin: 12px 12px 0;
    padding: 12px;
    border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent);
    border-radius: var(--r-md);
    background: var(--warn-soft);
    color: var(--fg-0);
    font-size: var(--fs-sm);
    line-height: 1.5;
    flex: none;
  }
  .notice :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--warn);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    overflow-wrap: anywhere;
  }
  ol {
    margin: 2px 0;
    padding-inline-start: 18px;
  }
  li + li {
    margin-top: 2px;
  }
  .action {
    margin-top: 4px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-weight: 600;
  }
  .action:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .action:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
  }
</style>
