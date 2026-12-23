<script lang="ts">
  import { onMount } from "svelte";
  import * as api from "./lib/api";
  import EmptyState from "./lib/components/EmptyState.svelte";
  import Rail from "./lib/components/Rail.svelte";
  import Toast from "./lib/components/Toast.svelte";
  import { route } from "./lib/route.svelte";
  import { changes } from "./lib/stores/changes.svelte";
  import { repo } from "./lib/stores/repo.svelte";
  import Branches from "./screens/Branches.svelte";
  import Changes from "./screens/Changes.svelte";
  import History from "./screens/History.svelte";
  import Repositories from "./screens/Repositories.svelte";

  const titles = {
    changes: "Changes",
    history: "History",
    branches: "Branches",
    locks: "Locks",
    repositories: "Repositories",
  } as const;
  const icons = {
    changes: "changes",
    history: "history",
    branches: "branches",
    locks: "locks",
    repositories: "pulls",
  } as const;

  let { runtimeMissing = api.runtimeMissing() }: { runtimeMissing?: boolean } = $props();

  onMount(() => {
    if (runtimeMissing) return;
    void changes.startWatching();
    void repo.loadRecents();
    // Browser preview only: open the fixture so every screen shows data
    // (`?empty` keeps the no-repository state). Null inside Tauri.
    void api.mockAutoOpen().then((path) => {
      if (path) void repo.open(path);
    });
    return () => changes.stopWatching();
  });
</script>

{#if runtimeMissing}
  <div class="missing" role="alert">
    <div class="missing-card">
      <h1>Barrage Gate must run as the desktop app</h1>
      <p>
        This window has no Git backend: it is the web build opened in a browser. Start Barrage Gate from its
        installer or with <code>cargo tauri dev</code>.
      </p>
    </div>
  </div>
{:else}
<div class="shell">
  <Rail />
  <main class="content">
    {#if route.current === "changes"}
      <Changes />
    {:else if route.current === "history"}
      <History />
    {:else if route.current === "branches"}
      <Branches />
    {:else if route.current === "repositories"}
      <Repositories />
    {:else}
      <div class="placeholder">
        <h1>{titles[route.current]}</h1>
        <EmptyState
          icon={icons[route.current]}
          title="{titles[route.current]} arrives in the next step"
          body={repo.summary ? undefined : "Open a local repository to get started."}
        />
      </div>
    {/if}
  </main>
</div>
<Toast />
{/if}

<style>
  .missing {
    height: 100%;
    display: grid;
    place-items: center;
    padding: 24px;
    background: var(--ground);
  }
  .missing-card {
    max-width: 520px;
    padding: 24px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-panel);
    background: var(--surface);
  }
  .missing-card h1 {
    font-size: 20px;
    margin: 0 0 8px;
  }
  .missing-card p {
    margin: 0;
    color: var(--text-2);
    line-height: 1.5;
  }
  .shell {
    display: flex;
    height: 100%;
  }
  .content {
    flex: 1;
    min-width: 0;
    background: var(--panel);
    overflow: hidden;
  }
  .placeholder {
    height: 100%;
    display: flex;
    flex-direction: column;
    padding: 24px;
  }
  h1 {
    margin: 0 0 8px;
    font-size: 20px;
    font-weight: 700;
  }
</style>
