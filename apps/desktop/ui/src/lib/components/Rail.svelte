<script lang="ts">
  import Icon from "./Icon.svelte";
  import type { IconName } from "./Icon.svelte";
  import { route } from "../route.svelte";
  import type { Route } from "../route.svelte";
  import { remoteHost } from "../format";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";

  type NavItem = { id: Route; label: string; icon: IconName; count?: number; strong?: boolean };

  const items: NavItem[] = $derived([
    { id: "changes", label: "Changes", icon: "changes", count: repo.summary ? changes.total : undefined, strong: true },
    { id: "history", label: "History", icon: "history" },
    { id: "branches", label: "Branches", icon: "branches" },
    { id: "locks", label: "Locks", icon: "locks" },
    { id: "repositories", label: "Repositories", icon: "pulls" },
    { id: "settings", label: "Settings", icon: "settings" },
  ]);
  const host = $derived(repo.summary ? (remoteHost(repo.summary.remote) ?? "Local repository") : null);
</script>

<nav class="rail" aria-label="Main">
  <div class="brand">
    <span class="logo" aria-hidden="true"><Icon name="logo" size={16} /></span>
    <span class="brand-name">Barrage Gate</span>
  </div>

  <button class="repo-card" type="button" onclick={() => route.go("repositories")}>
    <span class={["repo-tile", repo.summary && "has-repo"]} aria-hidden="true">
      {#if repo.summary}{repo.summary.name.slice(0, 1).toUpperCase()}{:else}<Icon name="branch" size={16} />{/if}
    </span>
    <span class="repo-text">
      <bdi class="repo-name">{repo.summary?.name ?? "No repository"}</bdi>
      <span class="repo-host">{host ?? "Open a local repository"}</span>
    </span>
    <Icon name="chevron" size={14} />
  </button>

  <ul class="nav">
    {#each items as item (item.id)}
      <li>
        <button
          type="button"
          class={["nav-item", route.current === item.id && "active"]}
          aria-current={route.current === item.id ? "page" : undefined}
          onclick={() => route.go(item.id)}
        >
          <Icon name={item.icon} size={16} />
          <span class="nav-label">{item.label}</span>
          {#if item.count !== undefined && item.count > 0}
            <span class={["count", item.strong && "pill"]}>{item.count}</span>
          {/if}
        </button>
      </li>
    {/each}
  </ul>

  <div class="footer">
    <div class="status">
      <span class="dot" aria-hidden="true"></span>
      <span>Lock service not connected</span>
    </div>
    <div class="account">
      <span class="avatar" aria-hidden="true">?</span>
      <span class="account-name">Not signed in</span>
    </div>
  </div>
</nav>

<style>
  .rail {
    width: 232px;
    flex: none;
    height: 100%;
    background: var(--rail);
    border-right: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    padding: 16px 12px;
    gap: 16px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 4px;
  }
  .logo {
    width: 28px;
    height: 28px;
    border-radius: var(--radius-control);
    background: var(--primary);
    color: var(--ground);
    display: grid;
    place-items: center;
  }
  .brand-name {
    font-size: 15px;
    font-weight: 700;
  }
  .repo-card {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 8px;
    text-align: left;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    color: var(--text-3);
  }
  .repo-tile {
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: var(--radius-control);
    background: var(--surface-raised);
    color: var(--text-2);
    display: grid;
    place-items: center;
  }
  .repo-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .repo-name {
    font-weight: 600;
    color: var(--text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .repo-host {
    font-size: 11px;
    color: var(--text-3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .nav {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .nav-item {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 9px 10px;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-2);
    text-align: left;
  }
  .nav-item:hover {
    background: var(--surface);
  }
  .nav-item.active {
    background: var(--nav-active);
    color: var(--text);
    font-weight: 600;
  }
  .nav-label {
    flex: 1;
  }
  .count {
    font-size: 11px;
    color: var(--text-3);
  }
  .count.pill {
    background: var(--primary);
    color: var(--on-signal);
    border-radius: 999px;
    padding: 1px 8px;
    font-weight: 700;
  }
  .repo-tile.has-repo {
    background: var(--repo-tile);
    color: var(--signal-hover);
    font-weight: 700;
  }
  .footer {
    margin-top: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
    border-top: 1px solid var(--line);
    padding-top: 12px;
  }
  .status {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 11px;
    color: var(--text-3);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--status-off);
  }
  .account {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--text-2);
  }
  .avatar {
    width: 24px;
    height: 24px;
    border-radius: 50%;
    background: var(--surface-raised);
    display: grid;
    place-items: center;
    font-size: 11px;
    font-weight: 600;
  }
</style>
