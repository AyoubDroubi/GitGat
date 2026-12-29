<script lang="ts">
  import { firstClick } from "../lib/clicks";
  import { onMount, tick, untrack } from "svelte";
  import * as api from "../lib/api";
  import { isRefused, toApiError } from "../lib/api";
  import Icon from "../lib/components/Icon.svelte";
  import UnrealEngines from "../lib/components/UnrealEngines.svelte";
  import { keysDialog } from "../lib/components/KeysDialog.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import { toasts } from "../lib/stores/toast.svelte";
  import { view } from "../lib/view.svelte";
  import { theme } from "../lib/theme.svelte";
  import type { Theme, ToolVersions } from "../lib/types";
  // Read at build time; a test keeps it equal to the app's own version.
  import { version } from "../../package.json";

  let versions = $state<ToolVersions | null>(null);
  let versionsError = $state<string | null>(null);
  /** Whether git hands files to Git LFS in this repository; null: not known. */
  let lfsReady = $state<boolean | null>(null);
  let applying = $state(false);
  /** Outcome of the last "Optimise" run, shown under the button. */
  let applied = $state<{ ok: boolean; text: string } | null>(null);
  let dialog: HTMLDialogElement | undefined = $state();
  let cancelButton: HTMLButtonElement | undefined = $state();

  const themes: { id: Theme; label: string }[] = [
    { id: "dark", label: "Dark" },
    { id: "light", label: "Light" },
  ];

  onMount(() => {
    void api
      .toolVersions()
      .then((v) => (versions = v))
      .catch((e) => (versionsError = toApiError(e).message));
  });

  /** Four security faults were repaired in 3.8.1. */
  function isBefore381(version: string): boolean {
    const [major, minor, patch] = version.split(".").map((n) => Number.parseInt(n, 10) || 0);
    return major < 3 || (major === 3 && (minor < 8 || (minor === 8 && patch < 1)));
  }

  $effect(() => {
    void repo.opened;
    lfsReady = null;
    if (!repo.summary) return;
    const here = repo.here();
    api
      .lfsReady()
      .then((ready) => here.isOpen() && (lfsReady = ready))
      .catch(() => {});
  });

  /** `null` until it is known. */
  let optimised = $state<boolean | null>(null);

  // A result belongs to the repository it ran on.
  $effect(() => {
    void repo.opened;
    applied = null;
    applying = false;
    optimised = null;
    untrack(closeDialog);
    if (untrack(() => repo.summary)) untrack(() => void readOptimised());
  });

  async function readOptimised() {
    const here = repo.here();
    try {
      const on = await api.largeRepoSettings();
      if (here.isOpen()) optimised = on;
    } catch {
      // The button offers to turn it on, as if nothing were known.
    }
  }

  async function turnOff() {
    if (applying) return;
    applying = true;
    const here = repo.here();
    try {
      await api.removeLargeRepoSettings();
      if (here.isOpen()) applied = { ok: true, text: "Turned off. Git works here as it does everywhere else." };
    } catch (e) {
      if (!here.isOpen() || isRefused(e)) here.failed(e);
      else applied = { ok: false, text: `Could not turn it off: ${toApiError(e).message}` };
    } finally {
      if (here.isOpen()) {
        applying = false;
        void readOptimised();
      }
    }
  }

  async function askOptimise() {
    await tick();
    if (!dialog) return;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
    cancelButton?.focus();
  }

  function closeDialog() {
    if (!dialog) return;
    if (typeof dialog.close === "function") dialog.close();
    else dialog.removeAttribute("open");
  }

  async function optimise() {
    closeDialog();
    if (applying) return;
    applying = true;
    const here = repo.here();
    const name = repo.summary?.name ?? "the repository";
    try {
      await api.applyLargeRepoSettings();
      const text = `Large-repository settings applied to ${name}.`;
      if (here.isOpen()) applied = { ok: true, text };
      else toasts.success(text);
    } catch (e) {
      if (!here.isOpen() || isRefused(e)) here.failed(e);
      else applied = { ok: false, text: `Could not apply the settings: ${toApiError(e).message}` };
    } finally {
      if (here.isOpen()) {
        applying = false;
        void readOptimised();
      }
    }
  }
</script>

<div class="screen">
  <header class="head">
    <div class="title">
      <h1>Settings</h1>
      <span class="version">Barrage Gate {version}</span>
    </div>
    <p class="sub">Barrage Gate on this computer. Nothing here is synced or sent anywhere.</p>
  </header>

  <div class="body">
    <section class="card" aria-labelledby="tools-title">
      <h2 id="tools-title">Tools</h2>
      <dl class="list">
        <div class="item">
          <dt>Git</dt>
          <dd>
            {#if versions?.git}
              <code>{versions.git}</code>
            {:else if versions}
              <span class="missing"><Icon name="alert" size={13} />Not installed</span>
              <span class="note">Barrage Gate needs Git 2.45 or newer.</span>
            {:else if versionsError}
              <span class="missing"><Icon name="alert" size={13} />{versionsError}</span>
            {:else}
              <span class="note">Checking…</span>
            {/if}
          </dd>
        </div>
        <div class="item">
          <dt>Git LFS</dt>
          <dd>
            {#if versions?.gitLfs}
              <code>{versions.gitLfs}</code>
              {#if lfsReady === false}
                <span class="missing"><Icon name="alert" size={13} />Not set up</span>
              {:else if lfsReady}
                <span class="note">Set up</span>
              {/if}
              {#if isBefore381(versions.gitLfs)}<span class="note">3.8.1 repairs four security faults.</span>{/if}
            {:else if versions}
              <span class="missing"><Icon name="alert" size={13} />Not installed</span>
              <span class="note">
                File locking requires Git LFS. Install it, run <code>git lfs install</code> once, then restart Barrage
                Gate.
              </span>
            {:else if !versionsError}
              <span class="note">Checking…</span>
            {/if}
          </dd>
        </div>
      </dl>
    </section>

    <UnrealEngines />

    <section class="card" aria-labelledby="appearance-title">
      <h2 id="appearance-title">Appearance</h2>
      <div class="item">
        <span class="item-label" id="theme-label">Theme</span>
        <div class="segmented" role="radiogroup" aria-labelledby="theme-label">
          {#each themes as t (t.id)}
            <label class={["segment", theme.current === t.id && "active"]}>
              <input
                type="radio"
                name="theme"
                value={t.id}
                checked={theme.current === t.id}
                onchange={() => void theme.set(t.id)}
              />
              {t.label}
            </label>
          {/each}
        </div>
      </div>
      <div class="item">
        <span class="item-label">Keys</span>
        <button type="button" class="btn" onclick={() => (keysDialog.open = true)}>Keyboard shortcuts</button>
      </div>
    </section>

    <section class="card" aria-labelledby="repo-title">
      <h2 id="repo-title">Repository</h2>
      <label class="item">
        <span class="item-text">
          <span class="item-label">Check the server for new commits</span>
          <span class="note">When a repository opens, when you come back to this window after 5 minutes, and every 10 minutes while it is in front. It changes none of your files.</span>
        </span>
        <input type="checkbox" bind:checked={view.checks} />
      </label>
      <div class="item column">
        <div class="row">
          <span class="item-text">
            <span class="item-label">Large repositories{#if optimised}{" "}<span class="on">On</span>{/if}</span>
            <span class="note">
              {#if repo.summary}
                Faster status and checkout for <bdi>{repo.summary.name}</bdi>. Changes this repository's local Git
                config only.
              {:else}
                Open a repository first.
              {/if}
            </span>
          </span>
          {#if optimised}
            <button type="button" class="btn" disabled={applying} onclick={firstClick(() => void turnOff())}>Turn off</button>
          {:else}
            <button
              type="button"
              class="btn"
              disabled={!repo.summary || applying}
              onclick={() => void askOptimise()}>{applying ? "Applying…" : "Optimise for large repositories"}</button
            >
          {/if}
        </div>
        {#if applied}
          <p class={["result", applied.ok ? "ok" : "failed"]} role="status">
            <Icon name={applied.ok ? "check" : "alert"} size={14} />
            {applied.text}
          </p>
        {/if}
      </div>
    </section>
  </div>
</div>

<dialog bind:this={dialog} class="confirm" aria-labelledby="optimise-title">
  <h2 id="optimise-title">Optimise <bdi>{repo.summary?.name ?? "this repository"}</bdi> for large repositories?</h2>
  <p>These settings are written to this repository's <code>.git/config</code> only; your global Git config is not touched.</p>
  <ul>
    <li><code>core.fsmonitor=true</code> — Git starts a background file-system monitor, so status no longer scans every folder.</li>
    <li><code>core.untrackedCache=true</code> — remembers folders without new files between runs.</li>
    <li><code>index.version=4</code> — a smaller index file with compressed paths.</li>
    <li><code>feature.manyFiles=true</code> — Git's own preset for repositories with very many files.</li>
  </ul>
  <p class="hint">Other Git tools on this machine use the same settings for this repository.</p>
  <div class="dialog-actions">
    <button type="button" class="btn" bind:this={cancelButton} onclick={closeDialog}>Cancel</button>
    <button type="button" class="btn primary" onclick={() => void optimise()}>Apply settings</button>
  </div>
</dialog>

<style>
  .on {
    margin-left: 6px;
    color: var(--volt-text);
    font-size: var(--fs-xs);
  }
  .screen {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    background: var(--bg-0);
  }
  .head {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 18px 28px;
    border-bottom: 1px solid var(--line);
  }
  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-2xl);
    font-weight: 750;
    line-height: 1.1;
    letter-spacing: -0.02em;
  }
  .title {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 16px;
  }
  .version {
    color: var(--fg-1);
    font-size: var(--fs-sm);
    white-space: nowrap;
    user-select: text;
  }
  .sub {
    margin: 0;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 20px 28px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    max-width: 820px;
  }
  .card {
    background: var(--bg-1);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--fg-2);
  }
  .list {
    margin: 0;
    display: flex;
    flex-direction: column;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 16px;
    min-height: 44px;
    padding: 8px 0;
    border-top: 1px solid var(--line);
  }
  .card > .item:first-of-type,
  .list > .item:first-child {
    border-top: 0;
  }
  .item.column {
    flex-direction: column;
    align-items: stretch;
    border-top: 0;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  dt,
  .item-label {
    width: 160px;
    flex: none;
    font-weight: 600;
    color: var(--fg-0);
  }
  .item-text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .item-text .item-label {
    width: auto;
  }
  dd {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  code {
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    color: var(--fg-1);
  }
  .missing {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--fg-0);
    font-weight: 600;
  }
  .missing :global(svg) {
    flex: none;
    color: var(--warn);
  }
  .note {
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .segmented {
    display: flex;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 2px;
  }
  .segment {
    display: flex;
    align-items: center;
    padding: 6px 14px;
    border-radius: var(--r-xs);
    color: var(--fg-2);
    font-size: var(--fs-sm);
    cursor: pointer;
  }
  .segment.active {
    background: var(--bg-4);
    color: var(--fg-0);
    font-weight: 600;
  }
  .segment:focus-within {
    outline: 2px solid var(--volt-text);
    outline-offset: 1px;
  }
  .segment input {
    position: absolute;
    opacity: 0;
    width: 1px;
    height: 1px;
    margin: 0;
  }
  .btn {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 8px 14px;
    color: var(--fg-0);
    white-space: nowrap;
    flex: none;
  }
  .btn:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .btn:disabled {
    cursor: not-allowed;
    color: var(--fg-2);
    background: var(--bg-2);
  }
  .btn.primary {
    background: var(--grad-volt) border-box;
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 700;
  }
  .btn.primary:hover {
    background: var(--grad-volt) border-box;
    border-color: transparent;
    filter: brightness(1.07);
  }
  .result {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-sm);
  }
  .result.ok {
    color: var(--fg-0);
  }
  .result.failed {
    color: var(--fg-0);
  }
  .result.ok :global(svg) {
    color: var(--ok);
  }
  .result.failed :global(svg) {
    color: var(--err);
  }
  .confirm {
    width: min(560px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .confirm::backdrop {
    background: var(--overlay);
  }
  .confirm h2 {
    margin: 0 0 8px;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
    font-weight: 700;
    letter-spacing: 0;
    text-transform: none;
    color: var(--fg-0);
  }
  .confirm p {
    margin: 0 0 12px;
    color: var(--fg-2);
    line-height: 1.5;
  }
  .confirm ul {
    margin: 0 0 12px;
    padding: 10px 12px 10px 28px;
    background: var(--bg-0);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    color: var(--fg-1);
    line-height: 1.6;
  }
  .confirm .hint {
    font-size: var(--fs-sm);
  }
  .dialog-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
