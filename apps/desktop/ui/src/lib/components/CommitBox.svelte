<script lang="ts">
  import type { Snippet } from "svelte";
  import { commitLabel } from "../format";
  import { COUNT_FROM, LONG_SUMMARY, splitMessage } from "../commitWords";
  import { openMenu } from "../menu";
  import { Draft } from "../stores/drafts.svelte";
  import type { CommitHelp } from "../types";

  let {
    stagedCount,
    branch,
    busy = false,
    blocked = null,
    oncommit,
    status,
    draft = new Draft(),
    finish = null,
    suggestion = null,
    help = null,
    onidentity,
  }: {
    stagedCount: number;
    branch: string | null;
    busy?: boolean;
    /** Why nothing can be committed now (the button title). */
    blocked?: string | null;
    /** Receives the full message; resolve `true` to clear the fields. */
    oncommit: (message: string) => Promise<boolean> | boolean | void;
    /** Optional line above the button (lock summary later). */
    status?: Snippet;
    /** The text so far. It outlives this component. */
    draft?: Draft;
    /** The commit finishes something: the words of the button. It needs no staged file. */
    finish?: string | null;
    /** A summary made from the files. Tab takes it while the field is empty. */
    suggestion?: string | null;
    /** `null` until it is known. */
    help?: CommitHelp | null;
    onidentity?: (name: string, email: string) => Promise<boolean>;
  } = $props();

  const id = $props.id();
  let name = $state("");
  let email = $state("");
  let savingWho = $state(false);
  const whoIsMissing = $derived(help !== null && (help.name === null || help.email === null));
  // As people count: an Arabic letter with its marks is one.
  const letters = new Intl.Segmenter();
  const length = $derived([...letters.segment(draft.summary.trim())].length);
  const offer = $derived(draft.summary === "" && finish === null ? suggestion : null);

  let summaryInput: HTMLInputElement | undefined = $state();
  let descriptionInput: HTMLTextAreaElement | undefined = $state();

  const something = $derived(stagedCount > 0 || finish !== null);
  const why = $derived.by(() => {
    if (busy) return null;
    if (blocked) return blocked;
    if (!something) return "Stage at least one file.";
    if (whoIsMissing) return "Say who is committing.";
    return draft.summary.trim() ? null : "Write a summary.";
  });
  const canCommit = $derived(!busy && why === null);
  const label = $derived(finish ?? commitLabel(stagedCount, branch));

  async function submit() {
    if (!something || busy || blocked || whoIsMissing) return;
    // Another repository may be open when the answer comes.
    const sent = draft;
    const { summary, description } = sent;
    if (!summary.trim()) {
      summaryInput?.focus();
      return;
    }
    const body = sent.description.trim();
    const message = body ? `${sent.summary.trim()}\n\n${body}` : sent.summary.trim();
    const ok = await oncommit(message);
    // What was typed while it ran belongs to the next commit.
    if (ok && sent.summary === summary && sent.description === description) sent.clear();
  }

  function write(message: string) {
    Object.assign(draft, splitMessage(message));
    draft.typed();
    summaryInput?.focus();
  }

  function useTemplate(template: string) {
    draft.description = draft.description.trim() ? `${draft.description.trimEnd()}\n\n${template}` : template;
    draft.typed();
    descriptionInput?.focus();
  }

  function showLast(e: KeyboardEvent) {
    if (!help || !summaryInput) return;
    const { messages, template } = help;
    if (messages.length === 0 && !template) return;
    e.preventDefault();
    openMenu(
      summaryInput,
      [
        ...messages.map((m) => ({ label: splitMessage(m).summary, run: () => write(m) })),
        "line",
        template !== null && { label: "Use the template of this repository", run: () => useTemplate(template) },
      ],
      { title: "Your last messages", keyboard: true },
    );
  }

  /** Several lines: the first one is the summary, the others belong below. */
  function onSummaryPaste(e: ClipboardEvent) {
    const text = e.clipboardData?.getData("text/plain") ?? "";
    if (!/[\r\n]/.test(text.trim())) return;
    e.preventDefault();
    const { summary, description } = splitMessage(text);
    const field = e.currentTarget as HTMLInputElement;
    const [from, to] = [field.selectionStart ?? draft.summary.length, field.selectionEnd ?? draft.summary.length];
    draft.summary = draft.summary.slice(0, from) + summary + draft.summary.slice(to);
    draft.description = [draft.description.trim(), description].filter(Boolean).join("\n\n");
    draft.typed();
  }

  async function saveWho() {
    if (!onidentity || savingWho) return;
    savingWho = true;
    if (await onidentity(name || help?.name || "", email || help?.email || "")) summaryInput?.focus();
    savingWho = false;
  }

  function onWhoKeydown(e: KeyboardEvent) {
    if (e.key !== "Enter" || e.isComposing || !(e.target instanceof HTMLInputElement)) return;
    e.preventDefault();
    void saveWho();
  }

  /** Enter would submit the form: a commit after half a sentence, with no way back. */
  function onSummaryKeydown(e: KeyboardEvent) {
    const plain = !e.isComposing && !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey;
    if (e.key === "Tab" && plain && offer) {
      e.preventDefault();
      write(offer);
      return;
    }
    if (e.key === "ArrowUp" && plain && draft.summary === "") return showLast(e);
    // With isComposing the key only ends the word of an input method.
    if (e.key !== "Enter" || e.isComposing || e.ctrlKey || e.metaKey) return;
    e.preventDefault();
    descriptionInput?.focus();
  }

  function onWindowKeydown(e: KeyboardEvent) {
    // A modal (e.g. the discard confirmation) or a handler that already took
    // the key wins: never commit behind a dialog.
    if (e.defaultPrevented || document.querySelector("dialog[open]")) return;
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey) {
      e.preventDefault();
      void submit();
    }
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<form
  class="box"
  aria-label="Commit"
  oninput={() => draft.typed()}
  onsubmit={(e) => {
    e.preventDefault();
    void submit();
  }}
>
  <label class="field">
    <span class="field-label">Summary</span>
    <input
      bind:this={summaryInput}
      bind:value={draft.summary}
      onkeydown={onSummaryKeydown}
      onpaste={onSummaryPaste}
      aria-describedby={offer || length >= COUNT_FROM ? `${id}-hint` : undefined}
      dir="auto"
      required
      autocomplete="off"
      spellcheck="true"
      placeholder="Describe the change"
    />
  </label>
  {#if offer}
    <span class="hint" id={`${id}-hint`}>Tab takes: <bdi>{offer}</bdi></span>
  {:else if length >= COUNT_FROM}
    <span class="hint" class:over={length > LONG_SUMMARY} id={`${id}-hint`}>
      {length}{length > LONG_SUMMARY ? ` · shorter than ${LONG_SUMMARY + 1} reads better in lists` : ""}
    </span>
  {/if}
  <label class="field">
    <span class="field-label">Description</span>
    <textarea bind:this={descriptionInput} bind:value={draft.description} dir="auto" rows="2" placeholder="Optional"></textarea>
  </label>
  {#if whoIsMissing && onidentity}
    <div class="who" role="group" aria-labelledby={`${id}-who`} onkeydown={onWhoKeydown}>
      <strong id={`${id}-who`}>Who is committing?</strong>
      <span>Git has no name and e-mail for this repository yet.</span>
      <input
        value={name || help?.name || ""}
        oninput={(e) => {
          e.stopPropagation();
          name = e.currentTarget.value;
        }}
        dir="auto"
        placeholder="Name"
        aria-label="Name"
        autocomplete="name"
      />
      <input
        value={email || help?.email || ""}
        oninput={(e) => {
          e.stopPropagation();
          email = e.currentTarget.value;
        }}
        dir="ltr"
        type="email"
        placeholder="E-mail"
        aria-label="E-mail"
        autocomplete="email"
      />
      <button type="button" class="save" disabled={savingWho} onclick={() => void saveWho()}>Save for this repository</button>
    </div>
  {/if}
  {@render status?.()}
  <button type="submit" class="commit" disabled={!canCommit} title={blocked} aria-describedby={why ? `${id}-why` : undefined}>
    {busy ? "Committing…" : label}
    {#if !busy}<kbd aria-hidden="true">Ctrl Enter</kbd>{/if}
  </button>
  {#if why}
    <span class="hint" id={`${id}-why`}>{why}</span>
  {:else if help?.name}
    <span class="hint" title={help.email}>as <bdi>{help.name}</bdi></span>
  {/if}
</form>

<style>
  .box {
    margin: 12px;
    padding: 12px;
    background: var(--bg-2);
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    display: flex;
    flex-direction: column;
    gap: 10px;
    flex: none;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .field-label {
    font-size: var(--fs-xs);
    color: var(--fg-2);
    font-weight: 600;
  }
  input,
  textarea {
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 9px 10px;
    color: var(--fg-0);
    resize: none;
  }
  input::placeholder,
  textarea::placeholder {
    color: var(--fg-2);
  }
  .hint {
    color: var(--fg-2);
    font-size: var(--fs-sm);
    line-height: 1.4;
    overflow-wrap: anywhere;
  }
  .hint.over {
    color: var(--warn-text);
  }
  .who {
    display: flex;
    flex-direction: column;
    gap: 8px;
    font-size: var(--fs-sm);
    line-height: 1.4;
  }
  .save {
    align-self: flex-start;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 7px 12px;
    color: var(--fg-0);
  }
  /* A short window needs the height for the list. */
  @media (max-height: 760px) {
    textarea:not(:focus) {
      height: calc(1lh + 20px);
    }
  }
  .commit {
    background: var(--grad-volt) border-box;
    border: 0;
    border-radius: var(--r-sm);
    padding: 10px;
    color: var(--volt-ink);
    font-weight: 700;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .commit kbd {
    margin-inline-start: 6px;
    font-family: var(--font-ui);
    font-size: var(--fs-xs);
    font-weight: 500;
  }
  .commit:hover:not(:disabled) {
    filter: brightness(1.07);
  }
  .commit:disabled {
    background: var(--bg-3);
    color: var(--fg-2);
    cursor: not-allowed;
  }
</style>
