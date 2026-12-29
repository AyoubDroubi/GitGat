<script lang="ts">
  import { firstClick } from "../clicks";
  import { formatBytes, splitPath } from "../format";
  import { changes } from "../stores/changes.svelte";
  import Icon from "./Icon.svelte";

  const SHOWN = 3;
  const folders = $derived(changes.warnings.filter((w) => w.kind === "unrealFolder"));
  const inFolders = $derived(folders.reduce((sum, w) => sum + w.files, 0));
  const files = $derived(changes.warnings.filter((w) => w.kind !== "unrealFolder" && w.kind !== "unprotected"));
  const rules = $derived(changes.warnings.filter((w) => w.kind === "unprotected"));
  const off = $derived(changes.busy || changes.gitLocked);

  const show = (path: string) => changes.select({ path, side: "staged" });
</script>

{#if changes.unchecked.length > 0}
  <div class="warning" role="note" aria-label="Not checked">
    <Icon name="alert" size={14} />
    <span>
      The check for {changes.unchecked.length === 2 ? "passwords, large files and conflict signs" : changes.unchecked[0] === "passwords" ? "passwords" : "large files and conflict signs"} could not run.
      <button type="button" class="warning-act" onclick={firstClick(() => void changes.searchSecrets())}>Try again</button>
    </span>
  </div>
{/if}
{#each rules as w (w.path)}
  {@const types = w.types.slice(0, SHOWN)}
  <div class="warning" role="note" aria-label="Fewer files are protected">
    <Icon name="alert" size={14} />
    <span>
      This commit changes the rules:
      {#each types as type, i (type)}{i === 0 ? "" : i === types.length - 1 && w.types.length <= SHOWN ? " and " : ", "}<bdi class="mono" dir="ltr">{type}</bdi>{/each}{w.types.length > SHOWN ? " and other types" : ""}
      {w.types.length === 1 ? "is" : "are"} no longer protected ({w.files.toLocaleString("en")} {w.files === 1 ? "file" : "files"}).
      <button type="button" class="warning-act" onclick={() => show(w.path)}>Show</button>
    </span>
  </div>
{/each}
{#if folders.length > 0}
  <div class="warning" role="note" aria-label="Folders that Unreal makes itself">
    <Icon name="alert" size={14} />
    <span>
      Unreal makes {#each folders.slice(0, SHOWN) as w, i (w.path)}{i === 0 ? "" : i === Math.min(folders.length, SHOWN) - 1 && folders.length <= SHOWN ? " and " : ", "}<bdi dir="ltr" title={w.path}>{splitPath(w.path.slice(0, -1)).name}/</bdi>{/each}{folders.length > SHOWN ? " and other folders" : ""}
      itself. {inFolders.toLocaleString("en")}
      {inFolders === 1 ? "file of them is" : "files of them are"} staged.
      <button
        type="button"
        class="warning-act"
        disabled={off}
        onclick={firstClick(() => void changes.ignoreFolders(folders.map((w) => w.path)))}>Ignore them</button
      >
    </span>
  </div>
{/if}
{#each changes.halfLevels.slice(0, SHOWN) as half (half.level)}
  {@const name = splitPath(half.level).name.replace(/\.umap$/i, "")}
  <div class="warning" role="note" aria-label={`Part of ${name}`}>
    <Icon name="alert" size={14} />
    <span>
      {half.left.length.toLocaleString("en")} more {half.left.length === 1 ? "file" : "files"} of <bdi dir="ltr" title={half.level}>{name}</bdi>
      {half.left.length === 1 ? "is" : "are"} not staged.
      <button type="button" class="warning-act" disabled={off} onclick={firstClick(() => void changes.stage(half.left))}>Stage them</button>
      <button type="button" class="warning-act" onclick={() => changes.select({ path: half.left[0], side: "unstaged" })}>Show</button>
      <button type="button" class="warning-act" onclick={firstClick(() => changes.leaveHalf(half.level))}>Leave out</button>
    </span>
  </div>
{/each}
{#each files.slice(0, SHOWN) as w (`${w.kind}:${w.path}`)}
  <div class="warning" role="note" aria-label={`Before you commit ${w.path}`}>
    <Icon name="alert" size={14} />
    <span>
      <bdi dir="ltr" title={w.path}>{splitPath(w.path).name}</bdi>{#if w.kind === "large"}
        is {formatBytes(w.bytes)} and not in Git LFS. It stays in the history for good.
        <button type="button" class="warning-act" disabled={off} onclick={firstClick(() => void changes.unstage([w.path]))}>Unstage</button>
      {:else if w.kind === "conflictSigns"}
        still holds conflict signs, from line {w.line} on.
        <button type="button" class="warning-act" onclick={() => show(w.path)}>Show</button>
      {:else}: every changed line differs only in its line ending.
        <button type="button" class="warning-act" onclick={() => show(w.path)}>Show</button>
      {/if}
    </span>
  </div>
{/each}
{#if files.length > SHOWN}
  <div class="warning"><span>and {files.length - SHOWN} more files to look at</span></div>
{/if}

<style>
  .warning {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    font-size: var(--fs-sm);
    color: var(--fg-1);
    overflow-wrap: anywhere;
  }
  .warning :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--warn);
  }
  .warning-act {
    padding: 0;
    border: 0;
    background: none;
    color: var(--fg-0);
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }
  .warning-act:disabled {
    color: var(--fg-2);
    cursor: default;
  }
</style>
