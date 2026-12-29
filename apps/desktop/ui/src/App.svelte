<script lang="ts">
  import { onMount, untrack } from "svelte";
  import * as api from "./lib/api";
  import CloneDialog from "./lib/components/CloneDialog.svelte";
  import CombineDialog from "./lib/components/CombineDialog.svelte";
  import DropFolder from "./lib/components/DropFolder.svelte";
  import StartRepoDialog from "./lib/components/StartRepoDialog.svelte";
  import OlderCopyDialog from "./lib/components/OlderCopyDialog.svelte";
  import KeysDialog, { keysDialog } from "./lib/components/KeysDialog.svelte";
  import Rail from "./lib/components/Rail.svelte";
  import Toast from "./lib/components/Toast.svelte";
  import { branchList } from "./lib/components/TopBar.svelte";
  import { letterOf } from "./lib/keys";
  import { route, routes } from "./lib/route.svelte";
  import { changes } from "./lib/stores/changes.svelte";
  import { elsewhere } from "./lib/stores/elsewhere.svelte";
  import { repo } from "./lib/stores/repo.svelte";
  import { sync, watchExternalChanges } from "./lib/stores/sync.svelte";
  import { toasts } from "./lib/stores/toast.svelte";
  import Assets from "./screens/Assets.svelte";
  import RepoFiles from "./screens/RepoFiles.svelte";
  import Branches from "./screens/Branches.svelte";
  import Changes from "./screens/Changes.svelte";
  import History from "./screens/History.svelte";
  import Repositories from "./screens/Repositories.svelte";
  import Settings from "./screens/Settings.svelte";

  let { runtimeMissing = api.runtimeMissing() }: { runtimeMissing?: boolean } = $props();

  /** The browser's own menu (Back, Refresh, Print) stays only where text can be edited or copied. */
  function onContextMenu(e: MouseEvent) {
    const inText = e.target instanceof Element && e.target.closest("input:not([type=checkbox], [type=radio]), textarea");
    if (!inText && !window.getSelection()?.toString()) e.preventDefault();
  }

  function onKeydown(e: KeyboardEvent) {
    const typing = e.target instanceof Element && e.target.closest("input, textarea");
    if (e.key === "F5") {
      if (repo.summary) changes.scheduleRefresh();
    } else if (document.querySelector("dialog[open]")) {
      // A question waits for its answer first.
      return;
    } else if (e.key === "F1" || ((e.key === "?" || e.key === "؟") && !typing)) {
      keysDialog.open = true;
    } else if (e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
      const letter = letterOf(e);
      if (letter === "o") {
        e.preventDefault();
        void repo.pickAndOpen();
        return;
      }
      if (letter === "b" && document.querySelector(".topbar")) {
        e.preventDefault();
        branchList.open = !branchList.open;
        return;
      }
      const to = routes[Number(/^Digit([1-9])$/.exec(e.code)?.[1]) - 1];
      if (!to) return;
      route.go(to);
    } else return;
    e.preventDefault();
  }

  // After an open, a switch, a fetch and a pull; other changes come through `watchExternalChanges`.
  $effect(() => {
    void repo.summary?.branch;
    void sync.lastFetched;
    if (repo.summary?.generation !== undefined && !runtimeMissing) untrack(() => void elsewhere.load());
  });

  $effect(() => {
    if (repo.summary?.generation !== undefined && !runtimeMissing) untrack(() => void sync.check());
  });

  /** Tells two windows apart, also in the taskbar and Alt+Tab. */
  const title = $derived(
    [repo.summary?.name, repo.summary?.branch ?? repo.summary?.detachedAt?.slice(0, 7), "Barrage Gate"]
      .filter(Boolean)
      .join(" · "),
  );
  $effect(() => {
    if (!runtimeMissing) api.setWindowTitle(title);
  });

  onMount(() => {
    if (runtimeMissing) return;
    const stopExternal = watchExternalChanges();
    const stopChecking = sync.startChecking();
    void changes.startWatching();
    api.startWarning().then(
      (warning) => warning && toasts.error(warning),
      (e) => toasts.error(e),
    );
    if (api.isMock()) {
      void repo.loadRecents();
      // Browser preview only: open the fixture so every screen shows data
      // (`?empty` keeps the no-repository state).
      void api.mockAutoOpen().then((path) => {
        if (path) void repo.open(path);
      });
    } else {
      // The app: reopen the last repository (silently skipped if it fails).
      void repo.reopenLast();
    }
    return () => {
      stopExternal();
      stopChecking();
      changes.stopWatching();
    };
  });
</script>

<svelte:window oncontextmenu={onContextMenu} onkeydown={onKeydown} />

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
    {:else if route.current === "assets"}
      <Assets />
    {:else if route.current === "files"}
      <RepoFiles />
    {:else if route.current === "repositories"}
      <Repositories />
    {:else}
      <Settings />
    {/if}
  </main>
</div>
<CloneDialog />
<CombineDialog />
<OlderCopyDialog />
<KeysDialog />
<DropFolder />
<StartRepoDialog />
<Toast />
{/if}

<style>
  .missing {
    height: 100%;
    display: grid;
    place-items: center;
    padding: 24px;
    background: var(--bg-app);
  }
  .missing-card {
    max-width: 520px;
    padding: 24px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    background: var(--bg-2);
  }
  .missing-card h1 {
    font-family: var(--font-display);
    font-size: var(--fs-xl);
    letter-spacing: -0.02em;
    margin: 0 0 8px;
  }
  .missing-card p {
    margin: 0;
    color: var(--fg-1);
    line-height: 1.5;
  }
  .shell {
    display: flex;
    height: 100%;
  }
  .content {
    flex: 1;
    min-width: 0;
    background: var(--bg-0);
    overflow: hidden;
  }
</style>
