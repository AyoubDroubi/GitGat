<script module lang="ts">
  /**
   * Texts of the person that were not written yet, for the next time the dialog
   * opens. Not part of the dialog: that goes away with its screen.
   */
  export const kept = new Map<string, { text: string; kind: IgnoreKind }>();
</script>

<script lang="ts">
  import { tick, untrack } from "svelte";
  import * as api from "../api";
  import { friendlyMessage } from "../messages";
  import { repo } from "../stores/repo.svelte";
  import type { IgnoreKind, LicenceId, RepoFileView, RulePreview } from "../types";

  let {
    file,
    projects,
    first,
    licence,
    onclose,
    oncreated,
  }: {
    /** The file to create; null while the dialog is closed. */
    file: RepoFileView | null;
    projects: string[];
    /** The kind to suggest first. */
    first: IgnoreKind;
    /** What the person chose for the LICENSE. */
    licence: { id: LicenceId; year: number; holder: string } | null;
    onclose: () => void;
    oncreated: (file: RepoFileView, text: string) => void;
  } = $props();

  const KINDS: { id: IgnoreKind; label: string }[] = [
    { id: "unreal", label: "Unreal" },
    { id: "dotnet", label: ".NET" },
    { id: "node", label: "Node" },
    { id: "rust", label: "Rust" },
    { id: "unity", label: "Unity" },
    { id: "empty", label: "Empty" },
  ];
  /** After the last key, so that git is not asked for every letter. */
  const PREVIEW_MS = import.meta.env.MODE === "test" ? 0 : 400;

  let dialog: HTMLDialogElement | undefined = $state();
  let cancel: HTMLButtonElement | undefined = $state();
  /** What the dialog shows: stays while it closes. */
  let shown = $state<RepoFileView | null>(null);
  let kind = $state<IgnoreKind>("empty");
  let pluginPrograms = $state(false);
  let bakedLighting = $state(false);
  let text = $state("");
  /** The last suggestion: a text that differs from it is the person's own. */
  let suggested = $state("");
  let replaceAsked = $state(false);
  let preview = $state<RulePreview | null>(null);
  let writing = $state(false);
  let error = $state<string | null>(null);
  let asked = 0;
  /** Under which name `kept` holds the text of this file. */
  let key = "";

  const isIgnore = $derived(shown?.id === "gitignore");

  $effect(() => {
    const next = file;
    untrack(() => {
      if (!dialog) return;
      if (next) {
        shown = next;
        kind = first;
        pluginPrograms = bakedLighting = replaceAsked = false;
        text = suggested = "";
        error = null;
        // Another licence is another text.
        const of = licence ? `${licence.id} ${licence.year} ${licence.holder}` : "";
        key = [repo.summary?.root, next.name, of].join("|");
        const mine = kept.get(key);
        if (mine) {
          // What was asked for the file before comes too late.
          asked++;
          kind = mine.kind;
          text = mine.text;
          replaceAsked = true;
        } else void suggest();
        if (dialog.open) return;
        if (typeof dialog.showModal === "function") dialog.showModal();
        else dialog.setAttribute("open", "");
        // The buttons are drawn only now that there is a file.
        void tick().then(() => cancel?.focus());
      } else if (dialog.open) {
        if (typeof dialog.close === "function") dialog.close();
        else dialog.removeAttribute("open");
      }
    });
  });

  // What the rules would hide, for the text as it stands.
  $effect(() => {
    const rules = text;
    preview = null;
    if (!file || file.id !== "gitignore" || rules === "") return;
    let current = true;
    const timer = setTimeout(() => {
      api.previewRules(rules).then(
        (p) => current && (preview = p),
        // Only a help: the file can be created without it.
        () => {},
      );
    }, PREVIEW_MS);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  });

  async function suggest() {
    if (!shown) return;
    replaceAsked = false;
    const mine = ++asked;
    const before = text;
    try {
      const next =
        shown.id === "license" && licence
          ? await api.licenceText(licence.id, licence.year, licence.holder)
          : await api.suggestRepoFile(shown.id, { kind, pluginPrograms, bakedLighting });
      if (mine !== asked) return;
      suggested = next;
      // Typed while it was on its way: the person's text stays.
      if (text === before) text = next;
      else replaceAsked = true;
    } catch (e) {
      if (mine === asked) error = friendlyMessage(api.toApiError(e));
    }
  }

  /** Escape closes it too, so nothing typed may be lost here. */
  function close() {
    // Also while it is written: that may fail.
    if (text !== suggested) kept.set(key, { text, kind });
    else kept.delete(key);
    onclose();
  }

  function changed() {
    if (text === suggested) void suggest();
    else replaceAsked = true;
  }

  async function create() {
    if (!shown || writing) return;
    const target = shown;
    const written = text;
    const mine = key;
    const here = repo.here();
    writing = true;
    error = null;
    try {
      await api.createRepoFile(target.id, written);
      kept.delete(mine);
      // Written: closing has nothing to keep.
      if (shown === target) suggested = written;
      if (here.isOpen()) oncreated(target, written);
    } catch (e) {
      // In a closed dialog nobody would see it.
      if (here.isOpen() && file && shown === target) error = friendlyMessage(api.toApiError(e));
      else here.failed(e);
    } finally {
      writing = false;
    }
  }

  const files = (n: number, what: string) => (n === 1 ? `1 ${what}file` : `${n.toLocaleString("en")} ${what}files`);
</script>

<dialog bind:this={dialog} class="create" aria-labelledby="create-title" onclose={close}>
  {#if shown}
    <h2 id="create-title">Create <bdi dir="ltr">{shown.name}</bdi></h2>
    <p>Gate writes this file into your repository. Nothing is committed: it appears in Changes and you decide.</p>
    {#if isIgnore}
      <div class="kinds" role="radiogroup" aria-label="Kind of project">
        {#each KINDS as k (k.id)}
          <label class={[kind === k.id && "on"]}>
            <input type="radio" name="ignore-kind" value={k.id} bind:group={kind} onchange={changed} />{k.label}
          </label>
        {/each}
      </div>
      {#if kind === "unreal"}
        <p class="note">
          {#if projects.length > 0}
            Found an Unreal project in
            {#each projects as p, i (p)}{i > 0 ? ", " : ""}<bdi class="mono" dir="ltr">/{p}</bdi>{/each}, so the rules start there.
          {:else}
            No Unreal project was found in this repository.
          {/if}
        </p>
      {/if}
    {/if}
    <textarea aria-label="Text of the file" dir="ltr" rows="11" spellcheck="false" bind:value={text}></textarea>
    {#if replaceAsked}
      <div class="ask">
        <span>You changed the text. Replace it with the suggestion?</span>
        <button type="button" onclick={() => void suggest()}>Replace my text</button>
        <button type="button" onclick={() => (replaceAsked = false)}>Keep it</button>
      </div>
    {/if}
    {#if isIgnore && kind === "unreal"}
      <label class="check">
        <input type="checkbox" bind:checked={pluginPrograms} onchange={changed} />
        <span>Also ignore the programs of plugins<small>Then everybody needs Visual Studio to open the project.</small></span>
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={bakedLighting} onchange={changed} />
        <span>Also ignore baked lighting<small>Then everybody builds it again.</small></span>
      </label>
    {/if}
    {#if isIgnore}
      <div class="count" aria-live="polite">
        {#if preview}
          Hides {files(preview.hidden.total, "new ")}.
          {#if preview.tracked.total > 0}
            {files(preview.tracked.total, "")} already in Git {preview.tracked.total === 1 ? "matches" : "match"} too and
            {preview.tracked.total === 1 ? "stays" : "stay"} there.
          {/if}
          {#if preview.hidden.total > 0}
            <details>
              <summary>Show</summary>
              <ul>
                {#each preview.hidden.paths as path (path)}<li><bdi class="mono" dir="ltr">{path}</bdi></li>{/each}
                {#if preview.hidden.total > preview.hidden.paths.length}<li>and {(preview.hidden.total - preview.hidden.paths.length).toLocaleString("en")} more</li>{/if}
              </ul>
            </details>
          {/if}
        {/if}
      </div>
    {/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" bind:this={cancel} onclick={close}>{writing ? "Close" : "Cancel"}</button>
      <button type="button" class="go" disabled={writing || text === ""} onclick={() => void create()}>
        {writing ? "Creating…" : "Create file"}
      </button>
    </div>
  {/if}
</dialog>

<style>
  .create {
    box-sizing: border-box;
    width: min(620px, calc(100vw - 48px));
    max-height: calc(100vh - 48px);
    overflow: auto;
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .create::backdrop {
    background: var(--overlay);
  }
  h2 {
    margin: 0 0 8px;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
  }
  p {
    margin: 0 0 12px;
    color: var(--fg-1);
    line-height: 1.5;
  }
  .note,
  .count,
  .ask {
    font-size: var(--fs-sm);
  }
  .kinds {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-bottom: 10px;
  }
  .kinds label {
    padding: 5px 12px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .kinds label.on {
    background: var(--bg-3);
    border-color: var(--volt-text);
    color: var(--fg-0);
    font-weight: 600;
  }
  .kinds label:focus-within {
    outline: 2px solid var(--volt-text);
    outline-offset: 2px;
  }
  .kinds input {
    position: absolute;
    opacity: 0;
  }
  textarea {
    box-sizing: border-box;
    display: block;
    width: 100%;
    margin-bottom: 12px;
    padding: 10px 12px;
    border: 1px solid var(--line-3);
    border-radius: var(--r-sm);
    background: var(--bg-0);
    color: var(--fg-0);
    font: 12px/1.55 var(--font-mono);
    resize: vertical;
  }
  .ask {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
  }
  .ask span {
    flex: 1;
  }
  .check {
    display: flex;
    gap: 9px;
    margin-bottom: 9px;
    font-size: var(--fs-sm);
  }
  .check small {
    display: block;
    color: var(--fg-1);
    font-size: var(--fs-xs);
  }
  .count {
    min-height: 1.5em;
    margin: 12px 0 16px;
    color: var(--fg-1);
  }
  .count ul {
    max-height: 140px;
    margin: 6px 0 0;
    padding: 0;
    overflow: auto;
    list-style: none;
  }
  .mono {
    font-size: var(--fs-xs);
    overflow-wrap: anywhere;
  }
  .error {
    color: var(--err);
  }
  /* In sight also when the window is low and the dialog scrolls. */
  .actions {
    position: sticky;
    bottom: -20px;
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin: 0 -20px -20px;
    padding: 12px 20px 20px;
    background: var(--bg-1);
  }
  button {
    padding: 6px 12px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  button:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  button:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
  .go:not(:disabled),
  .go:hover:not(:disabled) {
    background: var(--grad-volt);
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 600;
  }
</style>
