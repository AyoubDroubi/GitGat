<script lang="ts">
  import Rail from "./lib/components/Rail.svelte";
  import { route } from "./lib/route.svelte";

  const titles = {
    changes: "Changes",
    history: "History",
    branches: "Branches",
    locks: "Locks",
    repositories: "Repositories",
  } as const;
</script>

<div class="shell">
  <Rail />
  <main class="content">
    <h1>{titles[route.current]}</h1>
    <p class="empty">No repository open. Open a local repository to get started.</p>
  </main>
</div>

<style>
  .shell {
    display: flex;
    height: 100%;
  }
  .content {
    flex: 1;
    min-width: 0;
    padding: 24px;
    background: var(--panel);
  }
  h1 {
    margin: 0 0 8px;
    font-size: 20px;
    font-weight: 700;
  }
  .empty {
    margin: 0;
    color: var(--text-3);
  }
</style>
