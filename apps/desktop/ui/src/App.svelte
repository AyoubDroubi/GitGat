<script lang="ts">
  import { onMount } from "svelte";
  import * as api from "./lib/api";
  import EmptyState from "./lib/components/EmptyState.svelte";
  import Rail from "./lib/components/Rail.svelte";
  import Toast from "./lib/components/Toast.svelte";
  import { MOCK_ROOT } from "./lib/mock";
  import { route } from "./lib/route.svelte";
  import { changes } from "./lib/stores/changes.svelte";
  import { repo } from "./lib/stores/repo.svelte";
  import Changes from "./screens/Changes.svelte";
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

  onMount(() => {
    void changes.startWatching();
    void repo.loadRecents();
    // Browser preview: open the fixture so every screen shows data.
    // `?empty` keeps the no-repository state for checking it.
    if (api.isMock() && !new URLSearchParams(location.search).has("empty")) {
      void repo.open(MOCK_ROOT);
    }
  });
</script>

<div class="shell">
  <Rail />
  <main class="content">
    {#if route.current === "changes"}
      <Changes />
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

<style>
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
