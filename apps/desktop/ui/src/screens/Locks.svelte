<script lang="ts">
  import EmptyState from "../lib/components/EmptyState.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import LockBadge from "../lib/components/LockBadge.svelte";
  import VirtualList from "../lib/components/VirtualList.svelte";
  import { lockabilityWarning, relativeTime, splitPath } from "../lib/format";
  import { changes } from "../lib/stores/changes.svelte";
  import { locks } from "../lib/stores/locks.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import type { ChangeEntry, MockLock } from "../lib/types";

  type Tab = "all" | "mine" | "theirs";

  /** Lock actions exist only once the lock service does. */
  const KEEPER_HINT = "Coming with Barrage Keeper";
  const ROW = 56;

  let filter = $state("");
  let tab = $state<Tab>("all");
  let picked = $state<Set<string>>(new Set());
  let filterInput: HTMLInputElement | undefined = $state();

  $effect(() => {
    if (repo.summary) void locks.load();
  });

  const rules = $derived(locks.rules);
  const lockability = $derived(changes.view?.lockability);
  /** The fixture backend sends the full design; Rust sends no locks yet. */
  const mockLocks = $derived(rules?.mockLocks ?? null);
  const defaultBranch = $derived(rules?.source.split("/").slice(1).join("/") || "main");

  const needle = $derived(filter.trim().toLowerCase());
  const lockable = $derived(
    (changes.view?.entries ?? []).filter((e) => e.lockable && (!needle || e.path.toLowerCase().includes(needle))),
  );
  const lockableTotal = $derived((changes.view?.entries ?? []).filter((e) => e.lockable).length);

  const mine = $derived((mockLocks ?? []).filter((l) => l.owner === null));
  const theirs = $derived((mockLocks ?? []).filter((l) => l.owner !== null));
  const shownLocks = $derived(
    (tab === "mine" ? mine : tab === "theirs" ? theirs : (mockLocks ?? [])).filter(
      (l) => !needle || l.path.toLowerCase().includes(needle) || (l.owner ?? "you").toLowerCase().includes(needle),
    ),
  );

  function letter(e: ChangeEntry): string {
    if (e.conflicted) return "U";
    return e.unstaged ?? e.staged ?? "";
  }

  function tone(status: string): string {
    if (status === "A") return "added";
    if (status === "D" || status === "U") return "deleted";
    if (status === "?") return "untracked";
    return "modified";
  }

  const STATUS_NAME: Record<string, string> = {
    A: "added",
    M: "modified",
    D: "deleted",
    R: "renamed",
    C: "copied",
    T: "type changed",
    "?": "untracked",
    U: "conflicted",
  };

  function sideLabel(e: ChangeEntry): string {
    if (e.staged && (e.unstaged || e.conflicted)) return "Staged, changed again";
    return e.staged ? "Staged" : "Not staged";
  }

  function togglePick(path: string) {
    const next = new Set(picked);
    if (next.has(path)) next.delete(path);
    else next.add(path);
    picked = next;
  }

  const tabs: { id: Tab; label: string }[] = $derived([
    { id: "all", label: `All · ${mockLocks?.length ?? 0}` },
    { id: "mine", label: `Mine · ${mine.length}` },
    { id: "theirs", label: `Teammates · ${theirs.length}` },
  ]);

  function onTabKeydown(e: KeyboardEvent) {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const at = tabs.findIndex((t) => t.id === tab);
    const next = tabs[(at + (e.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length];
    tab = next.id;
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>(`[data-tab="${next.id}"]`)?.focus();
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      filterInput?.focus();
      filterInput?.select();
    }
  }

  function refresh() {
    void locks.load(true);
    void changes.refresh();
  }

  const ownerLabel = (l: MockLock) => l.owner ?? "You";
</script>

<svelte:window onkeydown={onWindowKeydown} />

{#if !repo.summary}
  <EmptyState
    icon="locks"
    title="No repository open"
    body="Open a local Git repository to see its lockable files."
    actionLabel="Open repository"
    busy={repo.opening}
    onaction={() => void repo.pickAndOpen()}
  />
{:else}
  <div class="screen">
    <header class="head">
      <div class="title">
        <h1>Locks</h1>
        <p class="rules">
          {#if locks.error}
            <span class="rules-error">Can't read the lockable rules: {locks.error}</span>
          {:else if rules}
            {#if rules.patterns.length > 0}
              Lockable:
              {#each rules.patterns as p (p)}<code class="pattern">{p}</code>{/each}
            {:else}
              No lockable patterns
            {/if}
            · rules read from <code>{rules.source}</code>
            {#if locks.updatedAt}· updated {relativeTime(locks.updatedAt / 1000)}{/if}
          {:else}
            Reading lockable rules…
          {/if}
        </p>
      </div>
      <div class="grow"></div>
      <button type="button" class="btn" disabled={locks.loading} onclick={refresh}>Refresh</button>
      <button type="button" class="btn primary" disabled title={KEEPER_HINT}>Lock files…</button>
    </header>

    <div class="body">
      {#if lockability?.state === "unavailable"}
        <div class="banner warn" role="alert">
          <Icon name="alert" size={16} />
          <span>{lockabilityWarning(lockability.message)}</span>
        </div>
      {/if}

      {#if !mockLocks}
        <div class="banner keeper" role="status" aria-label="Lock service">
          <span class="keeper-tile" aria-hidden="true"><Icon name="lock" size={18} /></span>
          <span class="keeper-text">
            <span class="keeper-title">Lock service not connected — locks arrive with Barrage Keeper</span>
            <span class="keeper-body">
              Until then nobody can lock or unlock files here. Below are the lockable files among your current changes.
            </span>
          </span>
        </div>
      {/if}

      <div class="cards">
        <div class="card" role="group" aria-label="Locked by you">
          <span class="card-label">Locked by you</span>
          {#if mockLocks}
            <span class="card-value mine">{mine.length}</span>
            <span class="card-note">Released when your PR merges into {defaultBranch}</span>
          {:else}
            <span class="card-value muted">—</span>
            <span class="card-note">Barrage Keeper not connected</span>
          {/if}
        </div>
        <div class="card" role="group" aria-label="Locked by teammates">
          <span class="card-label">Locked by teammates</span>
          {#if mockLocks}
            <span class="card-value theirs">{theirs.length}</span>
            <span class="card-note">Read-only on your machine</span>
          {:else}
            <span class="card-value muted">—</span>
            <span class="card-note">Barrage Keeper not connected</span>
          {/if}
        </div>
        {#if mockLocks}
          <div class="card" role="group" aria-label="Merge protection">
            <span class="card-label">Merge protection</span>
            <span class="card-statement">barrage/lock-check required on {defaultBranch}</span>
            <span class="card-note">2 people can bypass branch policies</span>
          </div>
        {:else}
          <div class="card" role="group" aria-label="Lockable in your changes">
            <span class="card-label">Lockable in your changes</span>
            <span class="card-value">{lockableTotal}</span>
            <span class="card-note">Matched against {rules?.source ?? "the default branch"}</span>
          </div>
        {/if}
      </div>

      <div class="toolbar">
        {#if mockLocks}
          <!-- svelte-ignore a11y_interactive_supports_focus -->
          <div class="tabs" role="tablist" aria-label="Filter locks" tabindex="-1" onkeydown={onTabKeydown}>
            {#each tabs as t (t.id)}
              <button
                type="button"
                role="tab"
                data-tab={t.id}
                class={["tab", tab === t.id && "active"]}
                aria-selected={tab === t.id}
                tabindex={tab === t.id ? 0 : -1}
                onclick={() => (tab = t.id)}>{t.label}</button
              >
            {/each}
          </div>
        {/if}
        <label class="filter">
          <Icon name="search" size={14} />
          <input
            bind:this={filterInput}
            bind:value={filter}
            aria-label={mockLocks ? "Filter by folder or owner" : "Filter by folder or file"}
            placeholder={mockLocks ? "Folder or owner" : "Folder or file"}
            onkeydown={(e) => {
              if (e.key === "Escape") filter = "";
            }}
          />
          <kbd>Ctrl K</kbd>
        </label>
        <div class="grow"></div>
        {#if mockLocks}
          <span class="muted-text">{picked.size} selected</span>
          <button type="button" class="btn small" disabled title={KEEPER_HINT}>Unlock selected</button>
        {/if}
      </div>

      {#if mockLocks}
        <div class="table">
          <div class="thead locks-grid" aria-hidden="true">
            <span></span><span>FILE</span><span>OWNER</span><span>SINCE</span><span></span>
          </div>
          <ul class="rows" aria-label="Locks">
            {#each shownLocks as l (l.path)}
              <li class={["row", "locks-grid", l.stale && "stale"]} data-path={l.path}>
                <input
                  type="checkbox"
                  checked={picked.has(l.path)}
                  aria-label="Select {splitPath(l.path).name}"
                  onchange={() => togglePick(l.path)}
                />
                <span class="file">
                  <bdi class="name" dir="ltr">{splitPath(l.path).name}</bdi>
                  <bdi class="folder mono" dir="ltr">{splitPath(l.path).folder}{l.newFile ? " · new file" : ""}</bdi>
                </span>
                <span class={["owner", l.owner === null ? "is-mine" : "is-theirs"]}>
                  <Icon name="lock" size={13} />
                  <bdi>{ownerLabel(l)}</bdi>
                </span>
                <span class={["since", l.stale && "stale-text"]}>{l.age}{l.stale ? " · stale" : ""}</span>
                <span class="actions">
                  {#if l.owner === null}
                    <button type="button" class="btn small" disabled title={KEEPER_HINT} aria-label="Unlock {splitPath(l.path).name}"
                      >Unlock</button
                    >
                  {:else if l.stale}
                    <button
                      type="button"
                      class="btn small"
                      disabled
                      title={KEEPER_HINT}
                      aria-label="Ask {l.owner} to unlock {splitPath(l.path).name}">Ask</button
                    >
                    <button
                      type="button"
                      class="btn small force"
                      disabled
                      title={KEEPER_HINT}
                      aria-label="Force unlock {splitPath(l.path).name}">Force unlock</button
                    >
                  {:else}
                    <button
                      type="button"
                      class="btn small"
                      disabled
                      title={KEEPER_HINT}
                      aria-label="Ask {l.owner} to unlock {splitPath(l.path).name}">Ask to unlock</button
                    >
                  {/if}
                </span>
              </li>
            {:else}
              <li class="none">No locks match the filter.</li>
            {/each}
          </ul>
        </div>
        <p class="foot">
          Force unlock is only shown to repository admins and asks for a reason. Every lock, unlock and force unlock is
          kept in the audit log.
        </p>
      {:else if !changes.view}
        <p class="foot">Reading status…</p>
      {:else if lockability?.state === "unavailable"}
        <p class="foot">Lockable files can't be listed until the rules can be read.</p>
      {:else}
        <div class="table grow-table">
          <div class="thead changes-grid" aria-hidden="true">
            <span></span><span>FILE</span><span>LOCK</span><span>CHANGE</span>
          </div>
          {#if lockable.length === 0}
            <p class="none">
              {lockableTotal === 0 ? "None of your current changes is a lockable file." : "No lockable file matches the filter."}
            </p>
          {:else}
            <div class="rows virtual" role="list" aria-label="Lockable files in your changes">
              <VirtualList items={lockable} rowHeight={ROW} overscan={8}>
                {#snippet row(e: ChangeEntry)}
                  <div class="row changes-grid" role="listitem" data-path={e.path}>
                    <span class={["letter", tone(letter(e))]} aria-hidden="true">{letter(e)}</span>
                    <span class="file">
                      <span class="sr-only">{STATUS_NAME[letter(e)] ?? letter(e)}:</span>
                      <bdi class="name" dir="ltr">{splitPath(e.path).name}</bdi>
                      <bdi class="folder mono" dir="ltr">{splitPath(e.path).folder}</bdi>
                    </span>
                    <span><LockBadge state="lockable" /></span>
                    <span class="since">{sideLabel(e)}</span>
                  </div>
                {/snippet}
              </VirtualList>
            </div>
          {/if}
        </div>
        <p class="foot">Locking, unlocking and the lock audit log arrive with Barrage Keeper.</p>
      {/if}
    </div>
  </div>
{/if}

<style>
  .screen {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    background: var(--ground);
  }
  .head {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 18px 28px;
    border-bottom: 1px solid var(--line);
  }
  .title {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  h1 {
    margin: 0;
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }
  .rules {
    margin: 0;
    color: var(--text-3);
    font-size: 12px;
  }
  .rules code {
    font-family: var(--font-mono);
    color: var(--text-2);
  }
  .pattern + .pattern {
    margin-left: 8px;
  }
  .rules-error {
    color: var(--lock-theirs-text);
  }
  .grow {
    flex: 1;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow-y: auto;
    padding-bottom: 20px;
  }
  .btn {
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    padding: 8px 14px;
    color: var(--text);
    white-space: nowrap;
  }
  .btn:hover:not(:disabled) {
    background: var(--surface-raised);
  }
  .btn:disabled {
    cursor: not-allowed;
    color: var(--text-4);
  }
  .btn.primary {
    background: var(--primary);
    border-color: var(--primary);
    color: var(--on-signal);
    font-weight: 700;
    padding: 8px 16px;
  }
  .btn.primary:disabled {
    background: var(--surface);
    border-color: var(--line-strong);
    color: var(--text-4);
  }
  .btn.small {
    background: transparent;
    border-color: var(--field-line);
    padding: 6px 12px;
    font-size: 12px;
  }
  .btn.force {
    border-color: var(--lock-theirs-line);
    color: var(--lock-theirs-text);
  }
  .btn.force:disabled {
    border-color: var(--line-strong);
    color: var(--text-4);
  }
  .banner {
    display: flex;
    gap: 12px;
    align-items: center;
    margin: 20px 28px 0;
    padding: 14px 16px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-panel);
    font-size: 12px;
    flex: none;
  }
  .warn {
    background: var(--lock-theirs-bg);
    color: var(--lock-theirs-text);
    align-items: flex-start;
  }
  .warn :global(svg) {
    flex: none;
    margin-top: 1px;
  }
  .keeper {
    background: var(--rail);
  }
  .keeper-tile {
    width: 36px;
    height: 36px;
    flex: none;
    border-radius: var(--radius-control);
    background: var(--stale-bg);
    color: var(--text-3);
    display: grid;
    place-items: center;
  }
  .keeper-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .keeper-title {
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
  }
  .keeper-body {
    color: var(--text-3);
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 16px;
    padding: 20px 28px 8px;
    flex: none;
  }
  .card {
    background: var(--rail);
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }
  .card-label {
    color: var(--text-3);
    font-size: 12px;
    font-weight: 600;
  }
  .card-value {
    font-size: 26px;
    font-weight: 700;
    line-height: 1.2;
  }
  .card-value.mine {
    color: var(--lock-mine-text);
  }
  .card-value.theirs {
    color: var(--lock-theirs-text);
  }
  .card-value.muted {
    color: var(--text-4);
  }
  .card-statement {
    font-size: 15px;
    font-weight: 600;
    color: var(--signal-hover);
    padding: 6px 0 4px;
  }
  .card-note {
    color: var(--text-3);
    font-size: 12px;
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 16px 28px 10px;
    flex: none;
  }
  .tabs {
    display: flex;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    padding: 2px;
  }
  .tab {
    background: transparent;
    border: 0;
    border-radius: var(--radius-badge);
    padding: 6px 12px;
    color: var(--text-3);
    font-size: 12px;
  }
  .tab.active {
    background: var(--toggle-active);
    color: var(--text);
  }
  .filter {
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    padding: 7px 10px;
    width: 260px;
    color: var(--text-3);
    margin-left: 8px;
  }
  .filter:focus-within {
    outline: 2px solid var(--signal);
    outline-offset: 2px;
  }
  .filter input {
    flex: 1;
    min-width: 0;
    background: transparent;
    border: 0;
    outline: none;
    color: var(--text);
    padding: 0;
  }
  .filter input::placeholder {
    color: var(--text-3);
  }
  kbd {
    font-family: var(--font-ui);
    font-size: 11px;
    color: var(--text-4);
  }
  .muted-text {
    color: var(--text-3);
    font-size: 12px;
  }
  .table {
    margin: 0 28px;
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    overflow: hidden;
    display: flex;
    flex-direction: column;
    flex: none;
  }
  .grow-table {
    flex: 1 1 0;
    min-height: 160px;
  }
  .locks-grid {
    display: grid;
    grid-template-columns: 40px minmax(0, 1fr) 200px 130px 180px;
    align-items: center;
  }
  .changes-grid {
    display: grid;
    grid-template-columns: 40px minmax(0, 1fr) 160px 180px;
    align-items: center;
  }
  .thead {
    padding: 10px 16px;
    background: var(--rail);
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.06em;
    color: var(--text-4);
  }
  .rows {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .rows.virtual {
    flex: 1;
    min-height: 0;
  }
  .row {
    padding: 12px 16px;
    border-top: 1px solid var(--line);
    background: var(--panel);
  }
  .virtual .row {
    height: 100%;
    padding: 0 16px;
  }
  .row.stale {
    background: var(--lock-theirs-row);
  }
  .row input {
    accent-color: var(--signal);
  }
  .file {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .name {
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .folder {
    color: var(--text-4);
    font-size: 11px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .owner {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .owner.is-mine :global(svg) {
    color: var(--lock-mine-text);
  }
  .owner.is-theirs :global(svg) {
    color: var(--lock-theirs-text);
  }
  .since {
    color: var(--text-3);
  }
  .stale-text {
    color: var(--lock-theirs-text);
    font-weight: 600;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .letter {
    font-family: var(--font-mono);
    font-weight: 600;
  }
  .letter.added {
    color: var(--added);
  }
  .letter.deleted {
    color: var(--deleted);
  }
  .letter.modified {
    color: var(--modified);
  }
  .letter.untracked {
    color: var(--text-4);
  }
  .none {
    margin: 0;
    padding: 16px;
    color: var(--text-3);
    border-top: 1px solid var(--line);
    background: var(--panel);
  }
  .foot {
    margin: 14px 28px 0;
    color: var(--text-4);
    font-size: 12px;
    flex: none;
  }
</style>
