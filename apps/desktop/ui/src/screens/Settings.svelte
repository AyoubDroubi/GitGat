<script lang="ts">
  import { onMount, tick } from "svelte";
  import * as api from "../lib/api";
  import { toApiError } from "../lib/api";
  import Icon from "../lib/components/Icon.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import { theme } from "../lib/theme.svelte";
  import type { Theme, ToolVersions } from "../lib/types";

  let versions = $state<ToolVersions | null>(null);
  let versionsError = $state<string | null>(null);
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

  // A result belongs to the repository it ran on.
  $effect(() => {
    void repo.summary?.root;
    applied = null;
  });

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
    const name = repo.summary?.name ?? "the repository";
    try {
      await api.applyLargeRepoSettings();
      applied = { ok: true, text: `Large-repository settings applied to ${name}.` };
    } catch (e) {
      applied = { ok: false, text: `Could not apply the settings: ${toApiError(e).message}` };
    } finally {
      applying = false;
    }
  }
</script>

<div class="screen">
  <header class="head">
    <h1>Settings</h1>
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
              <span class="missing">Not installed</span>
              <span class="note">Barrage Gate needs Git 2.45 or newer.</span>
            {:else if versionsError}
              <span class="missing">{versionsError}</span>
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
            {:else if versions}
              <span class="missing">Not installed</span>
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
    </section>

    <section class="card" aria-labelledby="repo-title">
      <h2 id="repo-title">Repository</h2>
      <div class="item column">
        <div class="row">
          <span class="item-text">
            <span class="item-label">Large repositories</span>
            <span class="note">
              {#if repo.summary}
                Faster status and checkout for <bdi>{repo.summary.name}</bdi>. Changes this repository's local Git
                config only.
              {:else}
                Open a repository first.
              {/if}
            </span>
          </span>
          <button
            type="button"
            class="btn"
            disabled={!repo.summary || applying}
            onclick={() => void askOptimise()}>{applying ? "Applying…" : "Optimise for large repositories"}</button
          >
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
    flex-direction: column;
    gap: 4px;
    padding: 18px 28px;
    border-bottom: 1px solid var(--line);
  }
  h1 {
    margin: 0;
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }
  .sub {
    margin: 0;
    color: var(--text-3);
    font-size: 12px;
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
    background: var(--rail);
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-4);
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
    color: var(--text);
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
    font-size: 12px;
    color: var(--text-2);
  }
  .missing {
    color: var(--lock-theirs-text);
    font-weight: 600;
  }
  .note {
    color: var(--text-3);
    font-size: 12px;
  }
  .segmented {
    display: flex;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    padding: 2px;
  }
  .segment {
    display: flex;
    align-items: center;
    padding: 6px 14px;
    border-radius: var(--radius-badge);
    color: var(--text-3);
    font-size: 12px;
    cursor: pointer;
  }
  .segment.active {
    background: var(--toggle-active);
    color: var(--text);
    font-weight: 600;
  }
  .segment:focus-within {
    outline: 2px solid var(--signal);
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
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    padding: 8px 14px;
    color: var(--text);
    white-space: nowrap;
    flex: none;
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
  }
  .btn.primary:hover {
    background: var(--primary-hover);
  }
  .result {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
  }
  .result.ok {
    color: var(--signal-text);
  }
  .result.failed {
    color: var(--lock-theirs-text);
  }
  .confirm {
    width: min(560px, calc(100vw - 48px));
    padding: 20px;
    background: var(--surface);
    color: var(--text);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-panel);
  }
  .confirm::backdrop {
    background: var(--backdrop);
  }
  .confirm h2 {
    margin: 0 0 8px;
    font-size: 15px;
    font-weight: 700;
    letter-spacing: 0;
    text-transform: none;
    color: var(--text);
  }
  .confirm p {
    margin: 0 0 12px;
    color: var(--text-3);
    line-height: 1.5;
  }
  .confirm ul {
    margin: 0 0 12px;
    padding: 10px 12px 10px 28px;
    background: var(--field);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    color: var(--text-2);
    line-height: 1.6;
  }
  .confirm .hint {
    font-size: 12px;
  }
  .dialog-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
