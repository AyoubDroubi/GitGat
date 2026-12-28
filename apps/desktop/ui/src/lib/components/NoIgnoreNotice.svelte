<script lang="ts" module>
  /** "Not now": quiet for these repositories until Gate starts again. */
  const quiet = new Set<string>();

  /** For tests. */
  export const forgetQuiet = () => quiet.clear();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import * as api from "../api";
  import { route } from "../route.svelte";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";
  import { repoFiles } from "../stores/repoFiles.svelte";

  let files = $state<number | null>(null);

  // Rules can come or go outside too.
  $effect(() => {
    void repo.opened;
    untrack(() => void look());
    return changes.onExternalChange(() => void look());
  });

  async function look() {
    const here = repo.here();
    const root = repo.summary?.root;
    if (!root || quiet.has(root)) return void (files = null);
    try {
      const found = await api.missingIgnore();
      if (here.isOpen()) files = found;
    } catch {
      // Only a hint: Repository files says what is wrong.
      if (here.isOpen()) files = null;
    }
  }

  function create() {
    repoFiles.wanted = "gitignore";
    route.go("files");
  }

  function notNow() {
    if (repo.summary) quiet.add(repo.summary.root);
    files = null;
  }
</script>

{#if files !== null}
  <div class="quiet" role="note" aria-label="No .gitignore">
    <span>
      This Unreal project has no .gitignore, so {files.toLocaleString("en")}
      {files === 1 ? "generated file shows" : "generated files show"} as new.
    </span>
    <button type="button" onclick={create}>Create…</button>
    <button type="button" onclick={notNow}>Not now</button>
  </div>
{/if}

<style>
  .quiet {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    padding: 9px 20px;
    border-bottom: 1px solid var(--line);
    color: var(--fg-1);
    font-size: var(--fs-sm);
    line-height: 1.45;
    flex: none;
  }
  .quiet span {
    flex: 1 1 100%;
  }
  button {
    padding: 0;
    border: 0;
    background: none;
    color: var(--fg-0);
    font: inherit;
    text-decoration: underline;
  }
</style>
