<script lang="ts">
  import { tick, untrack } from "svelte";
  import BranchRow from "../lib/components/BranchRow.svelte";
  import EmptyState from "../lib/components/EmptyState.svelte";
  import NoRepository from "../lib/components/NoRepository.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import { branchNameOf } from "../lib/branchName";
  import { firstClick } from "../lib/clicks";
  import * as api from "../lib/api";
  import { friendlyMessage } from "../lib/messages";
  import TopBar from "../lib/components/TopBar.svelte";
  import VirtualList from "../lib/components/VirtualList.svelte";
  import { copyKey, copyText } from "../lib/copy";
  import { historyDate, relativeTime, shortId } from "../lib/format";
  import { menuOn, type MenuEntry } from "../lib/menu";
  import { route } from "../lib/route.svelte";
  import { toasts } from "../lib/stores/toast.svelte";
  import { changes } from "../lib/stores/changes.svelte";
  import { branches } from "../lib/stores/branches.svelte";
  import { history } from "../lib/stores/history.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import { sync } from "../lib/stores/sync.svelte";
  import { tags } from "../lib/stores/tags.svelte";
  import { letterOf } from "../lib/keys";
  import type { BranchView, MergedBranch, RemoteBranchView, Tag } from "../lib/types";

  type Item =
    | { t: "header"; label: string; folds?: boolean }
    | { t: "local"; branch: BranchView; first: boolean; last: boolean }
    | { t: "remote"; branch: RemoteBranchView; first: boolean; last: boolean }
    | { t: "tag"; branch: Tag; first: boolean; last: boolean };

  const ROW = 44;

  let listEl: HTMLDivElement | undefined = $state();
  let list: { scrollToIndex(i: number): void } | undefined = $state();
  let deleteDialog: HTMLDialogElement | undefined = $state();
  let deleteCancel: HTMLButtonElement | undefined = $state();
  let newDialog: HTMLDialogElement | undefined = $state();
  let newInput: HTMLInputElement | undefined = $state();
  /** Item type and name: a tag may be called like a branch. */
  let selected = $state<string | null>(null);
  let query = $state("");
  let searchInput: HTMLInputElement | undefined = $state();
  let tagDialog: HTMLDialogElement | undefined = $state();
  let tagCancel: HTMLButtonElement | undefined = $state();
  let tagTarget = $state<string | null>(null);
  /** The new branch starts at a commit that was chosen elsewhere. */
  let newAt = $state.raw<{ id: string; label: string } | null>(null);
  let deleteTarget = $state<string | null>(null);
  let newName = $state("");
  let newError = $state<string | null>(null);
  let creating = $state(false);
  let newStart = $state("");
  let newSwitch = $state(true);
  /** What Git takes of the typed name. */
  const newTaken = $derived(branchNameOf(newName));
  let renameDialog: HTMLDialogElement | undefined = $state();
  let renameInput: HTMLInputElement | undefined = $state();
  let renaming = $state<string | null>(null);
  let renameTo = $state("");
  let renameError = $state<string | null>(null);
  const renameTaken = $derived(branchNameOf(renameTo));
  let cleanDialog: HTMLDialogElement | undefined = $state();
  let cleanCancel: HTMLButtonElement | undefined = $state();
  /** null: not read yet. */
  let merged = $state.raw<MergedBranch[] | null>(null);
  let mergedError = $state<string | null>(null);
  let going = $state<string[]>([]);

  const detachedAt = $derived(repo.summary?.detachedAt ?? null);
  const current = $derived(branches.local.find((b) => b.isHead) ?? null);
  const remoteNames = $derived([...new Set(branches.untracked.map((r) => r.name.split("/")[0]))]);
  const items = $derived.by<Item[]>(() => {
    const text = query.trim().toLowerCase();
    const matches = (x: { name: string }) => x.name.toLowerCase().includes(text);
    const out: Item[] = [];
    const local = branches.local.filter(matches);
    if (local.length > 0 || !text) out.push({ t: "header", label: `Local · ${local.length}` });
    local.forEach((branch, i) => out.push({ t: "local", branch, first: i === 0, last: i === local.length - 1 }));
    const found = tags.list.filter(matches);
    if (found.length > 0) {
      out.push({ t: "header", label: `Tags · ${found.length}`, folds: !text });
      if (tags.open || text) {
        found.forEach((tag, i) => out.push({ t: "tag", branch: tag, first: i === 0, last: i === found.length - 1 }));
      }
    }
    const remote = branches.untracked.filter(matches);
    if (remote.length > 0) {
      out.push({ t: "header", label: remoteNames.length === 1 ? `Remote · ${remoteNames[0]}` : "Remote" });
      remote.forEach((branch, i) => out.push({ t: "remote", branch, first: i === 0, last: i === remote.length - 1 }));
    }
    return out;
  });
  /** Why the buttons of the rows are off, null when they are not. */
  const blocked = $derived(
    sync.waiting ??
      (branches.busy
        ? "Wait until the change to the branches is done"
        : tags.busy
          ? "Wait until the change to the tag is done"
          : null),
  );
  const switchBlocked = $derived(
    blocked ?? (changes.gitLocked ? "git can't switch until the file index.lock is gone: see Changes" : null),
  );
  const fetched = $derived(
    sync.lastFetched ? `Last fetched ${relativeTime(sync.lastFetched / 1000)}` : "Not fetched yet this session: ahead and behind are from the last fetch",
  );

  $effect(() => {
    void repo.opened;
    untrack(() => {
      query = "";
      void branches.refresh();
    });
  });

  // A fetch, or another program, can bring tags with the branches.
  $effect(() => {
    void repo.opened;
    void branches.local;
    untrack(() => void tags.refresh());
  });

  function blockedText(count: number | null): string {
    if (count === null) return "You have uncommitted changes on";
    return `You have ${count} uncommitted ${count === 1 ? "change" : "changes"} on`;
  }

  function showModal(d: HTMLDialogElement | undefined) {
    if (!d) return;
    if (typeof d.showModal === "function") d.showModal();
    else d.setAttribute("open", "");
  }

  function closeModal(d: HTMLDialogElement | undefined) {
    if (!d) return;
    if (typeof d.close === "function") d.close();
    else d.removeAttribute("open");
  }

  async function focusItem(index: number) {
    list?.scrollToIndex(index);
    await tick();
    listEl?.querySelector<HTMLElement>(`[data-index="${index}"]`)?.focus();
  }

  const keyOf = (item: Exclude<Item, { t: "header" }>) => `${item.t}:${item.branch.name}`;

  function showTag(tag: Tag) {
    history.wanted = tag.commit;
    route.go("history");
  }

  function branchAt(tag: Tag) {
    newAt = { id: tag.commit, label: `The tag ${tag.name}` };
    void openNew();
  }

  async function askDeleteTag(name: string) {
    tagTarget = name;
    await tick();
    showModal(tagDialog);
    tagCancel?.focus();
  }

  async function confirmDeleteTag() {
    const name = tagTarget;
    closeModal(tagDialog);
    if (name) await tags.remove(name);
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || !["k", "f"].includes(letterOf(e))) return;
    if (!searchInput || document.querySelector("dialog[open]")) return;
    e.preventDefault();
    searchInput.focus();
    searchInput.select();
  }

  const copyName = (name: string) => void copyText(name, "Name copied");

  /** For the present branch: the newest of the branch that everybody's work goes to. */
  function updateItem(name: string, why: string | undefined): MenuEntry {
    const from = repo.summary?.defaultBranch;
    if (!from || from.slice(from.indexOf("/") + 1) === name) return null;
    return { label: `Update from ${from.slice(from.indexOf("/") + 1)}…`, why, run: () => void sync.askUpdate(from) };
  }

  function menuOf(item: Exclude<Item, { t: "header" }>): MenuEntry[] {
    const { name } = item.branch;
    if (item.t === "tag") {
      const busy = blocked ? "Another action is still running" : undefined;
      return [
        { label: "Show in History", keys: "Enter", run: () => showTag(item.branch) },
        { label: "New branch from here…", run: () => branchAt(item.branch) },
        { label: "Push tag", why: busy, run: () => void tags.push(name) },
        "line",
        { label: "Copy name", keys: "Ctrl+C", run: () => copyName(name) },
        "line",
        { label: "Delete…", keys: "Delete", danger: true, why: busy, run: () => void askDeleteTag(name) },
      ];
    }
    const why = blocked ? "Another action is still running" : undefined;
    const whyNoSwitch = why ?? (switchBlocked ? "git is locked by index.lock" : undefined);
    const into = current?.name;
    const bring: MenuEntry = into !== undefined && {
      label: `Bring into ${into}…`,
      why: whyNoSwitch,
      run: () => void sync.askUpdate(name),
    };
    const copy: MenuEntry = { label: "Copy name", keys: "Ctrl+C", run: () => copyName(name) };
    if (item.t === "remote") {
      return [{ label: "Check out", keys: "Enter", why: whyNoSwitch, run: () => activate(item) }, bring, "line", copy];
    }
    const { isHead, upstream, gone, ahead } = item.branch;
    const isPublished = upstream !== null && !gone;
    return [
      !isHead && { label: "Switch", keys: "Enter", why: whyNoSwitch, run: () => activate(item) },
      (!isPublished || ahead > 0) && {
        label: isPublished ? "Push" : "Publish",
        why,
        run: () => void sync.run("push", name, !isPublished),
      },
      isHead ? updateItem(name, whyNoSwitch) : bring,
      "line",
      { label: "Rename…", why, run: () => void askRename(name) },
      copy,
      "line",
      !isHead && { label: "Delete…", keys: "Delete", danger: true, why, run: () => void askDelete(name) },
    ];
  }

  $effect(() => {
    if (!listEl) return;
    return menuOn(listEl, "[data-row-button]", (row) => {
      const item = items[Number(row.dataset.index)];
      if (!item || item.t === "header") return null;
      selected = keyOf(item);
      return { items: menuOf(item) };
    });
  });

  function onListKeydown(e: KeyboardEvent) {
    if (!(e.target instanceof HTMLElement) || !e.target.matches("[data-row-button]")) return;
    const at = Number(e.target.dataset.index);
    const on = items[at];
    if (on && on.t !== "header" && copyKey(e) === "short") {
      e.preventDefault();
      copyName(on.branch.name);
      return;
    }
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.key === "Delete") {
      const item = items[at];
      if (item?.t === "local" && !item.branch.isHead && !blocked) void askDelete(item.branch.name);
      if (item?.t === "tag" && !blocked) void askDeleteTag(item.branch.name);
      return;
    }
    if (!["ArrowDown", "ArrowUp", "PageDown", "PageUp", "Home", "End"].includes(e.key)) return;
    e.preventDefault();
    const page = Math.max(1, Math.floor((listEl?.clientHeight ?? 0) / ROW) - 1);
    // Where the search for a row that is no heading starts, and which way.
    const from = { Home: -1, End: items.length, PageDown: Math.min(items.length, at + page + 1), PageUp: Math.max(-1, at - page - 1) }[e.key] ?? at;
    const step = ["ArrowDown", "Home", "PageUp"].includes(e.key) ? 1 : -1;
    for (let i = from + step; i >= 0 && i < items.length; i += step) {
      const item = items[i];
      if (item.t !== "header") {
        selected = keyOf(item);
        void focusItem(i);
        return;
      }
    }
  }

  function activate(item: Item) {
    if (item.t === "tag") return showTag(item.branch);
    if (switchBlocked) return;
    if (item.t === "local") {
      if (!item.branch.isHead) void switchTo(item.branch.name);
    } else if (item.t === "remote") void branches.checkout(item.branch.name);
  }

  async function askDelete(name: string) {
    deleteTarget = name;
    await tick();
    showModal(deleteDialog);
    deleteCancel?.focus();
  }

  // A question asked about one repository must not be answered for another.
  $effect(() => {
    void repo.opened;
    untrack(() => {
      deleteTarget = null;
      tagTarget = null;
      closeModal(tagDialog);
      closeModal(deleteDialog);
      closeModal(newDialog);
      closeModal(renameDialog);
      closeModal(cleanDialog);
    });
  });

  async function askRename(name: string) {
    renaming = name;
    renameTo = name;
    renameError = null;
    await tick();
    showModal(renameDialog);
    renameInput?.select();
  }

  async function submitRename(e: SubmitEvent) {
    e.preventDefault();
    if (!renaming || branches.busy) return;
    if (!renameTaken) {
      renameError = "Enter a branch name.";
      return;
    }
    if (renameTaken !== renaming) {
      const problem = await branches.rename(renaming, renameTaken);
      if (problem && !renameDialog?.open) {
        toasts.error({ kind: "git", message: `${renaming} was not renamed. ${problem}` });
        return;
      }
      if (problem) {
        renameError = problem;
        renameInput?.focus();
        return;
      }
    }
    closeModal(renameDialog);
  }

  async function askClean() {
    const here = repo.here();
    merged = null;
    mergedError = null;
    going = [];
    showModal(cleanDialog);
    cleanCancel?.focus();
    try {
      const found = await api.mergedBranches();
      if (!here.isOpen()) return;
      merged = found;
      going = found.map((b) => b.name);
    } catch (e) {
      if (here.isOpen()) mergedError = friendlyMessage(api.toApiError(e));
    }
  }

  async function confirmClean() {
    closeModal(cleanDialog);
    await branches.removeMerged(going);
  }

  async function confirmDelete() {
    const name = deleteTarget;
    closeModal(deleteDialog);
    if (name) await branches.remove(name);
  }

  $effect(() => {
    const name = branches.wanted;
    if (name === null || !branches.loaded) return;
    untrack(() => {
      newAt = branches.wantedStart;
      branches.wanted = null;
      branches.wantedStart = null;
      void openNew(name);
    });
  });

  async function openNew(name = "") {
    newName = name;
    newError = null;
    newStart = newAt?.id ?? current?.name ?? "";
    newSwitch = true;
    await tick();
    showModal(newDialog);
    newInput?.focus();
  }

  async function submitNew(e: SubmitEvent) {
    e.preventDefault();
    const name = newTaken;
    if (!name) {
      newError = "Enter a branch name.";
      return;
    }
    creating = true;
    const here = repo.here();
    const problem = await branches.create(name, newStart || undefined);
    creating = false;
    // Cancel or Escape meanwhile: the branch is there or not, but nobody waits for the switch.
    if (!newDialog?.open) {
      if (problem) toasts.error({ kind: "git", message: `${name} was not created. ${problem}` });
      return;
    }
    if (problem) {
      newError = problem;
      newInput?.focus();
      return;
    }
    closeModal(newDialog);
    // "" says that it did not work, and that a message says why.
    if (problem === null && newSwitch && here.isOpen()) await switchTo(name);
  }

  /** Why it was refused stands on this screen: said elsewhere when the person has left it. */
  async function switchTo(name: string) {
    const here = repo.here();
    if (await branches.switchTo(name)) return;
    if (here.isOpen() && branches.blocked && route.current !== "branches") {
      toasts.info(`Can't switch to ${name} yet. Branches says why.`);
    }
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

{#if !repo.summary}
  <NoRepository icon="branches" body="Open a local Git repository to manage its branches." />
{:else}
  <div class="screen">
    <TopBar />
    <div class="page-head">
      <div class="titles">
        <h1>Branches</h1>
        <span class="subtitle">{fetched} · pull is fast-forward only</span>
      </div>
      <div class="grow"></div>
      <label class="filter">
        <Icon name="search" size={14} />
        <input
          bind:this={searchInput}
          bind:value={query}
          placeholder="Name"
          aria-label="Find a branch or tag"
          dir="auto"
          autocomplete="off"
          spellcheck="false"
          onkeydown={(e) => {
            if (e.key === "Escape") query = "";
            else if (e.key === "ArrowDown") void focusItem(items.findIndex((i) => i.t !== "header"));
            else return;
            e.preventDefault();
          }}
        />
        {#if !query}<kbd>Ctrl K</kbd>{/if}
      </label>
      <button type="button" class="btn" disabled={blocked !== null} title={blocked ?? undefined} onclick={() => void askClean()}>
        Clean up…
      </button>
      <button type="button" class={["btn", !(branches.error && !branches.loaded) && "primary"]} disabled={branches.busy} title={branches.busy ? (blocked ?? undefined) : undefined} onclick={() => ((newAt = null), void openNew())}>
        New branch
      </button>
    </div>

    <div class="body">
      <section class="lists" aria-label="Branches list">
        {#if branches.error && !branches.loaded}
          <div class="fill" role="alert">
            <EmptyState
              icon="alert"
              title="Can't list branches"
              body={branches.error}
              actionLabel="Try again"
              onaction={() => void branches.refresh()}
            />
          </div>
        {:else if !branches.loaded}
          <div class="fill loading" aria-busy="true" aria-live="polite">Reading the branches…</div>
        {:else}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="list" bind:this={listEl} onkeydown={onListKeydown}>
            <VirtualList bind:this={list} {items} rowHeight={ROW} overscan={10} label="Branches and tags">
              {#snippet row(item: Item, i: number)}
                {#if item.t === "header" && item.folds}
                  <button type="button" class="section-label fold" aria-expanded={tags.open} onclick={() => (tags.open = !tags.open)}>
                    <span aria-hidden="true">{tags.open ? "▾" : "▸"}</span> {item.label}
                  </button>
                {:else if item.t === "header"}
                  <div class="section-label">{item.label}</div>
                {:else if item.t === "local"}
                  <BranchRow
                    kind="local"
                    index={i}
                    branch={item.branch}
                    first={item.first}
                    last={item.last}
                    {blocked}
                    {switchBlocked}
                    selected={selected === keyOf(item)}
                    switching={branches.switching === item.branch.name}
                    onselect={() => (selected = keyOf(item))}
                    onactivate={() => activate(item)}
                    onswitch={() => void switchTo(item.branch.name)}
                    onpush={(setUpstream) => void sync.run("push", item.branch.name, setUpstream)}
                    ondelete={() => void askDelete(item.branch.name)}
                  />
                {:else if item.t === "tag"}
                  <BranchRow
                    kind="tag"
                    index={i}
                    branch={item.branch}
                    first={item.first}
                    last={item.last}
                    {blocked}
                    {switchBlocked}
                    selected={selected === keyOf(item)}
                    switching={false}
                    onselect={() => (selected = keyOf(item))}
                    onactivate={() => activate(item)}
                  />
                {:else}
                  <BranchRow
                    kind="remote"
                    index={i}
                    branch={item.branch}
                    first={item.first}
                    last={item.last}
                    {blocked}
                    {switchBlocked}
                    selected={selected === keyOf(item)}
                    switching={branches.switching === item.branch.name.slice(item.branch.name.indexOf("/") + 1)}
                    onselect={() => (selected = keyOf(item))}
                    onactivate={() => activate(item)}
                    oncheckout={() => void branches.checkout(item.branch.name)}
                  />
                {/if}
              {/snippet}
            </VirtualList>
            {#if items.length === 0}<p class="none" role="status">No branch or tag with “{query.trim()}” in its name.</p>{/if}
          </div>
        {/if}
      </section>

      <aside class="side" aria-label="Branch safety">
        <p class="honest">Gate never force-pushes, and it keeps a branch that is not merged.</p>

        {#if branches.blocked}
          <div class="alert" role="alert">
            <div class="alert-head">
              <span class="alert-title">Can't switch to <bdi>{branches.blocked.target}</bdi> yet</span>
              <button type="button" class="dismiss" aria-label="Close" onclick={() => (branches.blocked = null)}>
                <Icon name="close" size={12} />
              </button>
            </div>
            {#if branches.blocked.reason === "commits"}
              <span class="alert-body">
                No branch is checked out, and no branch or tag holds your last commits: switching away would lose them.
                Create a branch here first, then switch.
              </span>
              <div>
                <button type="button" class="btn" onclick={() => ((newAt = null), void openNew())}>Create a branch here</button>
              </div>
            {:else}
              <span class="alert-body">
                {blockedText(branches.blocked.count)} <bdi>{branches.blocked.from ?? "this branch"}</bdi>.
                {#if changes.leftOver.size > 0}
                  Some were left by a switch or pull that did not finish, or may hold somebody's own work. Changes marks
                  them: put those in order before you commit or discard anything.
                {:else}
                  Commit them or discard tracked changes first. Untracked files are left alone.
                {/if}
              </span>
              <div>
                <button type="button" class="btn" onclick={() => route.go("changes")}>Go to Changes</button>
              </div>
            {/if}
          </div>
        {/if}
      </aside>
    </div>
  </div>

  <dialog
    id="delete-branch"
    bind:this={deleteDialog}
    class="dialog"
    aria-labelledby="delete-branch-title"
    onclose={() => (deleteTarget = null)}
  >
    <h2 id="delete-branch-title">Delete branch <bdi class="mono">{deleteTarget}</bdi>?</h2>
    <p>
      Only a fully merged branch is deleted; if it has commits that exist nowhere else, Git refuses and nothing is
      lost. The remote branch is not touched.
    </p>
    <div class="dialog-actions">
      <button type="button" class="btn" bind:this={deleteCancel} onclick={() => closeModal(deleteDialog)}>Cancel</button>
      <button type="button" class="btn danger" onclick={() => void confirmDelete()}>Delete branch</button>
    </div>
  </dialog>

  <dialog id="delete-tag" bind:this={tagDialog} class="dialog" aria-labelledby="delete-tag-title" onclose={() => (tagTarget = null)}>
    <h2 id="delete-tag-title">Delete tag <bdi class="mono">{tagTarget}</bdi>?</h2>
    <p>Gate keeps the tag and its commit for 14 days. It asks the server first: a tag that is there too is not deleted, because the next fetch would bring it back.</p>
    <div class="dialog-actions">
      <button type="button" class="btn" bind:this={tagCancel} onclick={() => closeModal(tagDialog)}>Cancel</button>
      <button type="button" class="btn danger" onclick={() => void confirmDeleteTag()}>Delete tag</button>
    </div>
  </dialog>

  <dialog id="new-branch" bind:this={newDialog} class="dialog" aria-labelledby="new-branch-title">
    <form onsubmit={(e) => void submitNew(e)} novalidate>
      <h2 id="new-branch-title">New branch</h2>
      <label class="field">
        <span>Branch name</span>
        <input
          bind:this={newInput}
          bind:value={newName}
          class="mono"
          autocomplete="off"
          spellcheck="false"
          aria-invalid={newError ? "true" : undefined}
          aria-describedby={newError ? "new-branch-error" : undefined}
        />
      </label>
      {#if newError}
        <p id="new-branch-error" class="field-error" role="alert">{newError}</p>
      {/if}
      {#if newTaken !== "" && newTaken !== newName.trim()}
        <p class="start">Will be named <bdi class="mono">{newTaken}</bdi></p>
      {/if}
      <label class="field">
        <span>Start from</span>
        <select class="mono" bind:value={newStart}>
          {#if newAt}<option value={newAt.id}>{newAt.label}</option>{/if}
          {#if detachedAt}<option value="">The commit you are on ({shortId(detachedAt)})</option>{/if}
          {#each branches.local as b (b.name)}<option value={b.name}>{b.name}{b.isHead ? " (current)" : ""}</option>{/each}
          {#each branches.remote as b (b.name)}<option value={b.name}>{b.name}</option>{/each}
        </select>
      </label>
      <label class="check"><input type="checkbox" bind:checked={newSwitch} /> Switch to it</label>
      <div class="dialog-actions">
        <button type="button" class="btn" onclick={() => closeModal(newDialog)}>{creating ? "Close" : "Cancel"}</button>
        <button type="submit" class="btn primary" disabled={creating}>Create branch</button>
      </div>
    </form>
  </dialog>

  <dialog id="rename-branch" bind:this={renameDialog} class="dialog" aria-labelledby="rename-branch-title">
    <form onsubmit={(e) => void submitRename(e)} novalidate>
      <h2 id="rename-branch-title">Rename branch</h2>
      <label class="field">
        <span>New name</span>
        <input
          bind:this={renameInput}
          bind:value={renameTo}
          class="mono"
          autocomplete="off"
          spellcheck="false"
          aria-invalid={renameError ? "true" : undefined}
          aria-describedby={renameError ? "rename-branch-error" : undefined}
        />
      </label>
      {#if renameError}
        <p id="rename-branch-error" class="field-error" role="alert">{renameError}</p>
      {/if}
      {#if renameTaken !== "" && renameTaken !== renameTo.trim()}
        <p class="start">Will be named <bdi class="mono">{renameTaken}</bdi></p>
      {/if}
      <p class="start">The branch on the server keeps its old name.</p>
      <div class="dialog-actions">
        <button type="button" class="btn" onclick={() => closeModal(renameDialog)}>Cancel</button>
        <button type="submit" class="btn primary" disabled={branches.busy}>Rename</button>
      </div>
    </form>
  </dialog>

  <dialog id="clean-up" bind:this={cleanDialog} class="dialog" aria-labelledby="clean-up-title">
    <h2 id="clean-up-title">
      {#if !merged || merged.length === 0}Clean up merged branches{:else}Clean up {merged.length === 1
          ? "1 merged branch"
          : `${merged.length} merged branches`}?{/if}
    </h2>
    {#if mergedError}
      <p role="alert">{mergedError}</p>
    {:else if !merged}
      <p aria-busy="true">Looking for merged branches…</p>
    {:else if merged.length === 0}
      <p>No other branch has all its commits in the default branch.</p>
    {:else}
      <p>Everything in them is already in the default branch. The branches on the server stay.</p>
      <div class="ticks">
        {#each merged as b (b.name)}
          <label class="check">
            <input type="checkbox" value={b.name} bind:group={going} />
            <bdi class="mono" dir="ltr">{b.name}</bdi>
            <span>last commit {historyDate(b.time)}</span>
          </label>
        {/each}
      </div>
    {/if}
    <div class="dialog-actions">
      <button type="button" class="btn" bind:this={cleanCancel} onclick={() => closeModal(cleanDialog)}>
        {merged?.length ? "Cancel" : "Close"}
      </button>
      {#if merged?.length}
        <button type="button" class="btn danger" disabled={going.length === 0 || branches.busy} onclick={firstClick(() => void confirmClean())}>
          Delete {going.length === 1 ? "1 branch" : `${going.length} branches`}
        </button>
      {/if}
    </div>
  </dialog>
{/if}

<style>
  .screen {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
  }
  .page-head {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 18px 28px;
    border-bottom: 1px solid var(--line);
  }
  .titles {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-2xl);
    line-height: 1.1;
    letter-spacing: -0.02em;
    font-weight: 750;
  }
  .subtitle {
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .grow {
    flex: 1;
  }
  .body {
    flex: 1;
    display: flex;
    gap: 20px;
    padding: 8px 28px 20px;
    min-height: 0;
  }
  /* Large text or a small window: the list needs the whole width. */
  @media (max-width: 1040px) {
    .body {
      flex-direction: column;
      gap: 12px;
    }
    .side.side {
      width: auto;
      max-height: 38%;
      padding-top: 0;
    }
    /* The branches need the height; only a warning is worth it. */
    .side:not(:has(.alert)) {
      display: none;
    }
  }
  .lists {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .fill {
    flex: 1;
    min-height: 0;
  }
  .loading {
    display: grid;
    place-items: center;
    color: var(--fg-2);
  }
  .list {
    flex: 1;
    min-height: 0;
  }
  .section-label {
    height: 100%;
    display: flex;
    align-items: flex-end;
    padding-bottom: 10px;
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
  }
  .fold {
    width: 100%;
    gap: 6px;
    padding: 0 0 10px;
    border: 0;
    background: transparent;
    text-align: left;
  }
  .fold:hover {
    color: var(--fg-0);
  }
  .none {
    margin: 0;
    padding: 24px 0;
    color: var(--fg-1);
    overflow-wrap: anywhere;
  }
  .filter {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 0 1 220px;
    min-width: 110px;
    padding: 7px 10px;
    background: var(--bg-2);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-2);
  }
  .filter:focus-within {
    outline: 2px solid var(--volt-text);
    outline-offset: 2px;
  }
  .filter input {
    flex: 1;
    min-width: 0;
    padding: 0;
    background: transparent;
    border: 0;
    outline: none;
    color: var(--fg-0);
  }
  .filter input::placeholder {
    color: var(--fg-2);
  }
  kbd {
    font-family: var(--font-ui);
    font-size: var(--fs-xs);
    color: var(--fg-2);
    white-space: nowrap;
  }
  .side {
    width: 380px;
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding-top: 12px;
    overflow-y: auto;
  }
  .honest {
    margin: 0;
    color: var(--fg-2);
    font-size: var(--fs-sm);
    line-height: 1.5;
  }
  .alert {
    background: var(--warn-soft);
    border: 1px solid color-mix(in srgb, var(--warn) 40%, transparent);
    border-radius: var(--r-md);
    padding: 18px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .alert-head {
    display: flex;
    align-items: flex-start;
    gap: 8px;
  }
  .alert-title {
    flex: 1;
    font-weight: 600;
    color: var(--fg-0);
  }
  .alert-body {
    color: var(--fg-1);
    line-height: 1.5;
  }
  .dismiss {
    background: transparent;
    border: 0;
    color: var(--fg-2);
    padding: 2px;
    border-radius: var(--r-xs);
    display: flex;
  }
  .btn {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 7px 14px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  .btn:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .primary {
    background: var(--grad-volt) border-box;
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 700;
    font-size: var(--fs-md);
    padding: 8px 16px;
  }
  .primary:hover:not(:disabled) {
    background: var(--grad-volt) border-box;
    border-color: transparent;
    filter: brightness(1.07);
  }
  .btn:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
    border-color: var(--line-2);
  }
  .danger {
    background: var(--err);
    border-color: transparent;
    color: var(--bg-2);
    font-weight: 700;
  }
  .danger:hover:not(:disabled) {
    background: var(--err);
    border-color: transparent;
    filter: brightness(1.1);
  }
  .dialog {
    width: min(480px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .dialog::backdrop {
    background: var(--overlay);
  }
  .dialog h2 {
    margin: 0 0 12px;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
    overflow-wrap: anywhere;
  }
  .dialog p {
    margin: 0 0 16px;
    color: var(--fg-2);
    line-height: 1.5;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 8px;
  }
  .field span {
    font-size: var(--fs-sm);
    color: var(--fg-1);
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }
  .check span {
    margin-inline-start: auto;
    flex: none;
    color: var(--fg-2);
  }
  .ticks {
    max-height: 40vh;
    margin-bottom: 8px;
    overflow-y: auto;
  }
  .field select,
  .field input {
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 8px 10px;
    color: var(--fg-0);
  }
  .field input[aria-invalid="true"] {
    border-color: var(--err);
  }
  .dialog .field-error {
    margin: 0 0 8px;
    padding: 6px 10px;
    border-radius: var(--r-sm);
    background: var(--err-soft);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  .dialog .start {
    font-size: var(--fs-sm);
  }
  .dialog-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
