<script lang="ts">
  import Icon from "./Icon.svelte";
  import type { IconName } from "./Icon.svelte";
  import { route } from "../route.svelte";
  import type { Route } from "../route.svelte";
  import { copyText } from "../copy";
  import { remoteHost, shortLocation } from "../format";
  import { menuOn, openMenu } from "../menu";
  import { explorerItem, openTerminal } from "../outside";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";

  type NavItem = { id: Route; label: string; icon: IconName; count?: number; strong?: boolean };

  const items: NavItem[] = $derived([
    { id: "changes", label: "Changes", icon: "changes", count: repo.summary ? changes.total : undefined, strong: true },
    { id: "history", label: "History", icon: "history" },
    { id: "branches", label: "Branches", icon: "branches" },
    { id: "assets", label: "Assets", icon: "assets" },
    { id: "files", label: "Repository files", icon: "file" },
    { id: "repositories", label: "Repositories", icon: "pulls" },
    { id: "settings", label: "Settings", icon: "settings" },
  ]);
  function openRepositories(e: MouseEvent) {
    const recents = repo.recents.filter((r) => r.exists).slice(0, 8);
    if (recents.length === 0) return route.go("repositories");
    openMenu(
      e.currentTarget as Element,
      [
        ...recents.map((r) => {
          const isOpen = r.path === repo.summary?.root;
          return { label: r.name, checked: isOpen, run: () => void (isOpen || repo.open(r.path)) };
        }),
        "line",
        { label: "Open folder…", keys: "Ctrl+O", run: () => void repo.pickAndOpen() },
        { label: "All repositories", run: () => route.go("repositories") },
      ],
      { title: "Recent", keyboard: e.detail === 0 },
    );
  }

  const host = $derived(repo.summary ? remoteHost(repo.summary.remote) : null);
  let nav: HTMLElement | undefined = $state();

  $effect(() => {
    if (!nav) return;
    return menuOn(nav, ".repo-card", () => {
      const root = repo.summary?.root;
      if (!root) return null;
      return {
        items: [
          explorerItem(),
          { label: "Open in terminal", run: () => void openTerminal() },
          "line",
          { label: "Copy full path", run: () => void copyText(root, "Full path copied") },
        ],
      };
    });
  });
</script>

<nav bind:this={nav} class="rail" aria-label="Main">
  <div class="brand">
    <span class="logo" aria-hidden="true"><Icon name="logo" size={16} /></span>
    <span class="brand-name"><span class="brand-family">barrage</span> gate</span>
  </div>

  <button class="repo-card" type="button" title={repo.summary?.root} aria-haspopup="menu" onclick={openRepositories}>
    <span class={["repo-tile", repo.summary && "has-repo"]} aria-hidden="true">
      {#if repo.summary}{repo.summary.name.slice(0, 1).toUpperCase()}{:else}<Icon name="branch" size={16} />{/if}
    </span>
    <span class="repo-text">
      <bdi class="repo-name">{repo.summary?.name ?? (repo.opening ? "Opening your repository…" : "No repository")}</bdi>
      {#if repo.summary}
        <bdi class="repo-host" dir="ltr">{host ?? shortLocation(repo.summary.root)}</bdi>
      {:else if !repo.opening}
        <span class="repo-host">Open a local repository</span>
      {/if}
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
    background: var(--bg-1);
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
    border-radius: 8px;
    background: var(--grad-volt) border-box;
    color: var(--volt-ink);
    display: grid;
    place-items: center;
    box-shadow: 0 4px 16px -4px var(--volt-glow);
  }
  .brand-name {
    font-family: var(--font-display);
    font-size: 18px;
    font-weight: 800;
    letter-spacing: -0.03em;
  }
  .brand-family {
    font-weight: 500;
    color: var(--fg-1);
  }
  .repo-card {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 8px;
    text-align: left;
    background: var(--bg-2);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    color: var(--fg-2);
  }
  .repo-tile {
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: var(--r-sm);
    background: var(--bg-3);
    color: var(--fg-1);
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
    color: var(--fg-0);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .repo-host {
    font-size: var(--fs-xs);
    color: var(--fg-2);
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
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--fg-1);
    text-align: left;
  }
  .nav-item:hover {
    background: var(--hover-soft);
  }
  .nav-item.active {
    background: var(--bg-3);
    color: var(--fg-0);
    font-weight: 600;
  }
  .nav-item.active :global(svg) {
    color: var(--volt-text);
  }
  .nav-label {
    flex: 1;
  }
  .count {
    font-size: var(--fs-xs);
    color: var(--fg-2);
  }
  .nav-item.active .count:not(.pill) {
    color: var(--fg-1);
  }
  .count.pill {
    background: var(--grad-volt) border-box;
    color: var(--volt-ink);
    border-radius: 999px;
    padding: 1px 8px;
    font-weight: 700;
  }
  .repo-tile.has-repo {
    background: var(--volt-soft);
    color: var(--volt-text);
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
    font-size: var(--fs-xs);
    color: var(--fg-2);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--fg-2);
  }
  .account {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--fg-1);
  }
  .avatar {
    width: 24px;
    height: 24px;
    border-radius: 50%;
    background: var(--bg-3);
    display: grid;
    place-items: center;
    font-size: var(--fs-xs);
    font-weight: 600;
  }
</style>
