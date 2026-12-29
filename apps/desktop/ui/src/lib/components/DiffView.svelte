<script module lang="ts">
  import type { DiffLine, Hunk, LinesTo, PictureAt } from "../types";

  export type DiffMode = "unified" | "split";

  /** What can be done with single lines of the diff. */
  export interface LineWork {
    staged: boolean;
    disabled: boolean;
    run: (to: LinesTo, lines: DiffLine[], what: string) => void;
  }

  /** Wrapping stays on from file to file. */
  const look = $state({ wrap: false });
  /** Wrapped rows are all drawn, so a longer diff is not wrapped. */
  const WRAP_AT_MOST = 6000;

  /** The changes of a diff: lines that follow each other, with nothing unchanged between them. */
  export function changesIn(hunks: Hunk[]): DiffLine[][] {
    const out: DiffLine[][] = [];
    for (const hunk of hunks) {
      let open = false;
      for (const line of hunk.lines) {
        if (isChange(line)) {
          if (open) out[out.length - 1].push(line);
          else out.push([line]);
          open = true;
        } else if (line.kind === "context") open = false;
      }
    }
    return out;
  }

  const isChange = (line: DiffLine) => line.kind === "added" || line.kind === "deleted";

  export type UnifiedRow = { t: "hunk"; header: string; hunk: Hunk } | { t: "line"; line: DiffLine };
  export type SplitRow =
    | { t: "hunk"; header: string; hunk: Hunk }
    | { t: "pair"; left: DiffLine | null; right: DiffLine | null; changed: boolean }
    | { t: "note"; line: DiffLine };

  export function unifiedRows(hunks: Hunk[]): UnifiedRow[] {
    const out: UnifiedRow[] = [];
    for (const h of hunks) {
      out.push({ t: "hunk", header: h.header, hunk: h });
      for (const line of h.lines) out.push({ t: "line", line });
    }
    return out;
  }

  /** Context lines side by side; a deleted run pairs with the added run after it. */
  export function splitRows(hunks: Hunk[]): SplitRow[] {
    const out: SplitRow[] = [];
    for (const h of hunks) {
      out.push({ t: "hunk", header: h.header, hunk: h });
      let deleted: DiffLine[] = [];
      let added: DiffLine[] = [];
      const flush = () => {
        const n = Math.max(deleted.length, added.length);
        for (let i = 0; i < n; i++) {
          out.push({ t: "pair", left: deleted[i] ?? null, right: added[i] ?? null, changed: true });
        }
        deleted = [];
        added = [];
      };
      for (const line of h.lines) {
        if (line.kind === "deleted") {
          if (added.length) flush();
          deleted.push(line);
        } else if (line.kind === "added") {
          added.push(line);
        } else if (line.kind === "context") {
          flush();
          out.push({ t: "pair", left: line, right: line, changed: false });
        } else {
          flush();
          out.push({ t: "note", line });
        }
      }
      flush();
    }
    return out;
  }
</script>

<script lang="ts">
  import Pictures, { isPicture, type PictureMode } from "./Pictures.svelte";
  import { tick, untrack, type Snippet } from "svelte";
  import { copyKey, copyText } from "../copy";
  import { letterOf } from "../keys";
  import { formatBytes, splitPath } from "../format";
  import type { FileDiff } from "../types";
  import { changedWords, findIn, segments, type Piece } from "../words";
  import Icon from "./Icon.svelte";
  import VirtualList from "./VirtualList.svelte";
  import WrappedList from "./WrappedList.svelte";
  import { view } from "../view.svelte";

  let {
    diff,
    path = null,
    loading = false,
    fullLoading = false,
    mode = $bindable("unified"),
    onshowfull,
    failed = false,
    onretry,
    actions,
    notice,
    instead,
    renamedFrom = null,
    compare,
    lineWork: lines = null,
    onspaces,
    pictures = null,
  }: {
    diff: FileDiff | null;
    /** Header path while no diff is loaded yet. */
    path?: string | null;
    loading?: boolean;
    fullLoading?: boolean;
    mode?: DiffMode;
    onshowfull?: () => void;
    /** Nothing is shown because the diff could not be read. */
    failed?: boolean;
    onretry?: () => void;
    /** Buttons at the right of the header (Stage file, Discard). */
    actions?: Snippet;
    /** Card shown above the diff (e.g. a teammate's lock). */
    notice?: Snippet;
    /** Shown where the diff would be, for a file that has none. */
    instead?: Snippet;
    /** Its name before, when the change is a new name. */
    renamedFrom?: string | null;
    /** What can be done with the two versions of a file that is not text. */
    compare?: Snippet;
    /** `null`: this file goes as a whole. */
    lineWork?: LineWork | null;
    /** Asks for the diff again, after `view.ignoreSpaces` changed. */
    onspaces?: () => void;
    /** Where the two versions are, for a picture. */
    pictures?: { before: PictureAt; now: PictureAt } | null;
  } = $props();

  let pictureMode = $state<PictureMode>("side");
  let bothPictures = $state(false);

  // Without the spaces it is no patch: git could not find its lines.
  const lineWork = $derived(view.ignoreSpaces ? null : lines);

  const ROW = 22;

  const shownPath = $derived(diff?.path ?? path);
  const parts = $derived(shownPath ? splitPath(shownPath) : null);
  const text = $derived(diff?.kind.type === "text" ? diff.kind : null);
  const binary = $derived(diff?.kind.type === "binary" ? diff.kind : null);
  const isOneVersion = $derived(
    binary !== null && !renamedFrom && (binary.oldSize === null) !== (binary.newSize === null),
  );
  const isDrawn = $derived(binary !== null && !!pictures && !instead && isPicture(pictures.now.path));
  const unified = $derived(text ? unifiedRows(text.hunks) : []);
  const split = $derived(text && mode === "split" ? splitRows(text.hunks) : []);

  const changes = $derived(text ? changesIn(text.hunks) : []);
  /** The change that Previous and Next count from. */
  let now = $state(0);
  /** Only after the first step: a diff that was just opened marks nothing. */
  let stepped = $state(false);
  const canWrap = $derived(unified.length <= WRAP_AT_MOST);
  const wraps = $derived(look.wrap && canWrap);

  function step(by: number) {
    const next = now + by;
    if (next < 0 || next >= changes.length) return;
    now = next;
    stepped = true;
    scrollTo(changes[next][0]);
  }

  /** The chosen lines, or the change it stands at: its new lines, or the deleted ones when it has no others. */
  function copy() {
    const all = changes[now] ?? [];
    const added = all.filter((l) => l.kind === "added");
    const some = chosen.size > 0 ? changes.flat().filter((l) => chosen.has(l)) : added.length > 0 ? added : all;
    if (some.length > 0) void copyText(some.map((l) => l.text).join("\n"), `Copied ${count(some.length)}`);
  }

  /** The line that a changed line is compared with: the one beside it in the split view. */
  const partner = $derived.by(() => {
    const out = new Map<DiffLine, { before: DiffLine; after: DiffLine }>();
    for (const r of text ? splitRows(text.hunks) : []) {
      if (r.t !== "pair" || !r.changed || !r.left || !r.right) continue;
      const pair = { before: r.left, after: r.right };
      out.set(r.left, pair).set(r.right, pair);
    }
    return out;
  });
  const compared = new WeakMap<object, ReturnType<typeof changedWords>>();

  function wordsOf(line: DiffLine): Piece[] | null {
    const pair = partner.get(line);
    if (!pair) return null;
    let both = compared.get(pair);
    if (both === undefined) compared.set(pair, (both = changedWords(pair.before.text, pair.after.text)));
    return both && (line === pair.before ? both.before : both.after);
  }

  let finding = $state(false);
  let wanted = $state("");
  let foundAt = $state(0);
  let findInput: HTMLInputElement | undefined = $state();
  const lineList = $derived(finding && text ? text.hunks.flatMap((h) => h.lines).filter((l) => l.kind !== "noNewline") : []);
  const found = $derived(findIn(lineList.map((l) => l.text), wanted));
  const hits = $derived.by(() => {
    const out = new Map<DiffLine, { at: number; now: boolean }[]>();
    found.forEach((f, i) => {
      const line = lineList[f.line];
      const hit = { at: f.at, now: i === foundAt };
      const others = out.get(line);
      if (others) others.push(hit);
      else out.set(line, [hit]);
    });
    return out;
  });
  const foundText = $derived(
    wanted === "" ? "" : `${found.length === 0 ? "Not found" : `${foundAt + 1} of ${found.length}`}${text?.truncated ? " in the lines shown" : ""}`,
  );

  async function openFind() {
    finding = true;
    await tick();
    findInput?.focus();
    findInput?.select();
  }

  function closeFind() {
    finding = false;
    focusBody();
  }

  /** From the last one on to the first. */
  function goFound(by: number) {
    if (found.length === 0) return;
    foundAt = (foundAt + by + found.length) % found.length;
    scrollTo(lineList[found[foundAt].line]);
  }

  function onFindKeydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === "Enter" && e.target === findInput) goFound(e.shiftKey ? -1 : 1);
    else if (e.key === "Escape") closeFind();
    else if (e.ctrlKey && !e.altKey && letterOf(e) === "f") findInput?.select();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  const inStep = (line: DiffLine | null) => stepped && line !== null && changes[now]?.[0] === line;

  function onBodyKeydown(e: KeyboardEvent) {
    if (!text || e.altKey || e.metaKey) return;
    if (e.ctrlKey && !e.shiftKey && letterOf(e) === "f") {
      // Not the filter of the screen: the focus is in the diff.
      e.preventDefault();
      e.stopPropagation();
      void openFind();
      return;
    }
    if (e.key === "F7" && !e.ctrlKey) step(e.shiftKey ? -1 : 1);
    else if (copyKey(e) === "short") copy();
    else return;
    e.preventDefault();
  }

  /** A block that was cut has lines that nobody saw. */
  const blocks = $derived(text && lineWork ? (text.truncated ? text.hunks.slice(0, -1) : text.hunks) : []);
  const changesOf = (hunk: Hunk) => hunk.lines.filter(isChange);
  const choosable = $derived(new Set(blocks.flatMap(changesOf)));

  let chosen = $state.raw<ReadonlySet<DiffLine>>(new Set());
  /** Where Shift+click starts, and where the keys are: a block, or a line in it. */
  let at = $state.raw<{ hunk: Hunk; line: DiffLine | null } | null>(null);

  // Another diff has other lines, also when they look the same.
  $effect(() => {
    void diff;
    untrack(() => {
      chosen = new Set();
      at = null;
      now = 0;
      stepped = false;
      foundAt = 0;
    });
  });

  const chosenIn = (hunk: Hunk) => changesOf(hunk).filter((line) => chosen.has(line));

  function choose(hunk: Hunk, line: DiffLine, range: boolean) {
    const next = new Set(chosen);
    const all = changesOf(hunk);
    if (range && at?.hunk === hunk && at.line) {
      const [from, to] = [all.indexOf(at.line), all.indexOf(line)].sort((a, b) => a - b);
      for (const l of all.slice(from, to + 1)) next.add(l);
    } else if (!next.delete(line)) next.add(line);
    chosen = next;
    at = { hunk, line };
  }

  /** The chosen lines of a block, or all of it. */
  function run(to: LinesTo, hunk: Hunk) {
    if (!lineWork || lineWork.disabled) return;
    const some = chosenIn(hunk);
    lineWork.run(to, some.length > 0 ? some : changesOf(hunk), some.length > 0 ? count(some.length) : "block");
  }

  const count = (n: number) => `${n} ${n === 1 ? "line" : "lines"}`;
  const what = (hunk: Hunk) => (chosenIn(hunk).length > 0 ? count(chosenIn(hunk).length) : "block");
  const hunkOf = (line: DiffLine) => blocks.find((h) => h.lines.includes(line));

  /** Up and Down go from block to block, after Enter from line to line. */
  function onLinesKeydown(e: KeyboardEvent) {
    if (!lineWork || blocks.length === 0 || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.target instanceof HTMLButtonElement && (e.key === "Enter" || e.key === " ")) return;
    const hunk = at?.hunk ?? null;
    const line = at?.line ?? null;
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step !== 0) {
      if (hunk && line) {
        const all = changesOf(hunk);
        at = { hunk, line: all[all.indexOf(line) + step] ?? line };
      } else {
        const next = hunk ? blocks.indexOf(hunk) + step : step > 0 ? 0 : blocks.length - 1;
        at = { hunk: blocks[Math.min(blocks.length - 1, Math.max(0, next))], line: null };
      }
      showAt();
    } else if (e.key === "Enter" && hunk && !line) at = { hunk, line: changesOf(hunk)[0] ?? null };
    else if (e.key === " " && hunk && line) choose(hunk, line, false);
    else if (e.key === "Escape" && line && hunk) at = { hunk, line: null };
    else if (letterOf(e) === "s" && !e.shiftKey && hunk) run(lineWork.staged ? "unstage" : "stage", hunk);
    else return;
    e.preventDefault();
  }

  function showAt() {
    if (!at) return;
    const { hunk, line } = at;
    const index =
      mode === "unified"
        ? unified.findIndex((r) => (r.t === "hunk" ? !line && r.hunk === hunk : r.line === line))
        : split.findIndex((r) => (r.t === "hunk" ? !line && r.hunk === hunk : r.t === "pair" && line !== null && (r.left === line || r.right === line)));
    if (index >= 0) list?.scrollToIndex(index);
  }

  function scrollTo(line: DiffLine) {
    const index =
      mode === "unified"
        ? unified.findIndex((r) => r.t === "line" && r.line === line)
        : split.findIndex((r) => r.t === "pair" && (r.left === line || r.right === line));
    if (index >= 0) list?.scrollToIndex(index);
  }

  let list: { focus(): void; scrollToIndex(index: number): void } | undefined = $state();
  let body: HTMLDivElement | undefined = $state();

  /**
   * Moves keyboard focus into the diff (Enter in the file list): the line
   * list when there is one, else the binary card / message, else the body.
   */
  export function focusBody(): void {
    if (list) {
      list.focus();
      return;
    }
    const target = body?.querySelector<HTMLElement>("[data-focus-target]");
    (target ?? body)?.focus();
  }

  const marker = (kind: DiffLine["kind"]) =>
    kind === "added" ? "+" : kind === "deleted" ? "−" : kind === "noNewline" ? "" : " ";
</script>

{#snippet spaces()}
  {#if onspaces}
    <button
      type="button"
      aria-pressed={view.ignoreSpaces}
      title={lines && !view.ignoreSpaces ? "Meanwhile this file can only be staged as a whole" : undefined}
      onclick={() => {
        view.ignoreSpaces = !view.ignoreSpaces;
        onspaces();
      }}>Ignore spaces</button
    >
  {/if}
{/snippet}

{#snippet block(hunk: Hunk)}
  <div class={["hunk", at?.hunk === hunk && !at.line && "here"]}>
    <span>{hunk.header}</span>
    {#if lineWork && blocks.includes(hunk)}
      <span class="block-actions">
        {#if lineWork.staged}
          <button type="button" tabindex="-1" disabled={lineWork.disabled} onclick={() => run("unstage", hunk)}>Unstage {what(hunk)}</button>
        {:else}
          <button type="button" tabindex="-1" disabled={lineWork.disabled} onclick={() => run("stage", hunk)}>Stage {what(hunk)}</button>
          <button type="button" tabindex="-1" class="danger" disabled={lineWork.disabled} onclick={() => run("discard", hunk)}
            >Discard {what(hunk)}…</button
          >
        {/if}
      </span>
    {/if}
  </div>
{/snippet}

{#snippet number(line: DiffLine | null, side: "old" | "new")}
  {@const no = side === "old" ? line?.oldNo : line?.newNo}
  {#if line && choosable.has(line) && no != null}
    <button
      type="button"
      tabindex="-1"
      class={["num", side]}
      aria-pressed={chosen.has(line)}
      aria-label={`Choose ${line.kind} line ${no}`}
      onclick={(e) => {
        const hunk = hunkOf(line);
        if (hunk) choose(hunk, line, e.shiftKey);
      }}>{no}</button
    >
  {:else}
    <span class={["num", side]}>{no ?? ""}</span>
  {/if}
{/snippet}

{#snippet code(line: DiffLine)}
  <span class="code"
    >{#each segments(line.text, wordsOf(line), hits.get(line) ?? [], wanted.length) as s, i (i)}{#if s.hit}<mark class={[s.hit === "now" && "now", s.changed && "word"]}
          >{s.text}</mark
        >{:else if s.changed}<b class="word">{s.text}</b>{:else}{s.text}{/if}{/each}</span
  >
{/snippet}

{#snippet unifiedRow(r: UnifiedRow)}
  {#if r.t === "hunk"}
    {@render block(r.hunk)}
  {:else}
    <div class={["line", r.line.kind, chosen.has(r.line) && "picked", (at?.line === r.line || inStep(r.line)) && "here"]}>
      {@render number(r.line, "old")}
      {@render number(r.line, "new")}
      <span class="mark" aria-hidden="true">{marker(r.line.kind)}</span>
      {@render code(r.line)}
    </div>
  {/if}
{/snippet}

{#snippet splitRow(r: SplitRow)}
  {#if r.t === "hunk"}
    {@render block(r.hunk)}
  {:else if r.t === "note"}
    <div class="line noNewline"><span class="code">{r.line.text}</span></div>
  {:else}
    <div class={["pair", r.changed && "changed"]}>
      <div class={["half", "left", r.left?.kind ?? "empty", r.left && chosen.has(r.left) && "picked", ((r.left && at?.line === r.left) || inStep(r.left)) && "here"]}>
        {@render number(r.left, "old")}
        <span class="mark" aria-hidden="true">{r.left ? marker(r.left.kind) : ""}</span>
        {#if r.left}{@render code(r.left)}{/if}
      </div>
      <div class={["half", "right", r.right?.kind ?? "empty", r.right && chosen.has(r.right) && "picked", ((r.right && at?.line === r.right) || inStep(r.right)) && "here"]}>
        {@render number(r.right, "new")}
        <span class="mark" aria-hidden="true">{r.right ? marker(r.right.kind) : ""}</span>
        {#if r.right}{@render code(r.right)}{/if}
      </div>
    </div>
  {/if}
{/snippet}

<header class="bar">
  {#if parts}
    <bdi class="path" dir="ltr" title={shownPath}><span class="folder">{parts.folder}</span><span class="name">{parts.name}</span></bdi>
  {:else}
    <div class="grow"></div>
  {/if}
  {#if text}
    <div class="toggle" role="group" aria-label="Diff layout">
      <button type="button" aria-pressed={mode === "unified"} onclick={() => (mode = "unified")}
        >Unified</button
      >
      <button type="button" aria-pressed={mode === "split"} onclick={() => (mode = "split")}>Split</button>
    </div>
  {/if}
  {#if isDrawn && bothPictures}
    <div class="toggle" role="group" aria-label="Picture layout">
      <button type="button" aria-pressed={pictureMode === "side"} onclick={() => (pictureMode = "side")}>Side by side</button>
      <button type="button" aria-pressed={pictureMode === "over"} onclick={() => (pictureMode = "over")}>Overlay</button>
    </div>
  {/if}
  {@render actions?.()}
</header>
{#if text && changes.length > 0}
  <div class="steps" role="group" aria-label="Changes in this file">
    <span aria-live="polite">Change {now + 1} of {changes.length}</span>
    <button type="button" title="Previous change (Shift+F7)" disabled={now === 0} onclick={() => step(-1)}>Previous</button>
    <button type="button" title="Next change (F7)" disabled={now >= changes.length - 1} onclick={() => step(1)}>Next</button>
    <span class="gap"></span>
    <button
      type="button"
      aria-pressed={wraps}
      disabled={!canWrap}
      title={canWrap ? undefined : "This diff is too long to wrap its lines"}
      onclick={() => (look.wrap = !look.wrap)}>Wrap lines</button
    >
    {@render spaces()}
    <button type="button" title={chosen.size > 0 ? "Copy the chosen lines" : "Copy this change, without line numbers and signs"} onclick={copy}>Copy</button>
  </div>
{/if}

{#if text && finding}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="find-bar" onkeydown={onFindKeydown}>
    <input
      bind:this={findInput}
      value={wanted}
      oninput={(e) => {
        wanted = e.currentTarget.value;
        foundAt = 0;
        goFound(0);
      }}
      aria-label="Find in this file"
      dir="auto"
      autocomplete="off"
      spellcheck="false"
    />
    <span role="status">{foundText}</span>
    <button type="button" title="Previous (Shift+Enter)" disabled={found.length === 0} onclick={() => goFound(-1)}>Previous</button>
    <button type="button" title="Next (Enter)" disabled={found.length === 0} onclick={() => goFound(1)}>Next</button>
    <button type="button" title="Close (Esc)" onclick={closeFind}>Close</button>
  </div>
{/if}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="body" bind:this={body} role="group" aria-label="The changes of the file" tabindex="-1" aria-busy={loading} onkeydown={onBodyKeydown}>
  {#if notice}
    <div class="notice-slot">{@render notice()}</div>
  {/if}

  {#if instead}
    {@render instead()}
  {:else if !diff && failed && !loading}
    <div class="truncated" role="status">
      <span>The changes of this file could not be read.</span>
      <button type="button" onclick={() => onretry?.()}>Try again</button>
    </div>
  {:else if !diff}
    <p class="placeholder">{loading ? "Reading the diff…" : "Select a file to see its changes."}</p>
  {:else if isDrawn && pictures}
    <Pictures before={pictures.before} now={pictures.now} of={diff} mode={pictureMode} onboth={(both) => (bothPictures = both)} />
  {:else if binary}
    <div class="binary-card" tabindex="-1" data-focus-target>
      <div class="tile" aria-hidden="true">
        <Icon name="file" size={20} />
      </div>
      <div class="binary-text">
        <div class="binary-title">
          <span>Binary file</span>
          {#if binary.isLfs}<span class="tag">Git LFS</span>{/if}
        </div>
        <div class="sizes">
          {#if renamedFrom && binary.oldSize === null && binary.newSize !== null}
            Renamed from <bdi class="old-name" dir="ltr">{renamedFrom}</bdi> · {formatBytes(binary.newSize)}
          {:else if binary.oldSize === null && binary.newSize !== null}
            New file · {formatBytes(binary.newSize)}
          {:else if binary.newSize === null && binary.oldSize !== null}
            Deleted · was {formatBytes(binary.oldSize)}
          {:else if binary.oldSize !== null && binary.newSize !== null}
            {formatBytes(binary.oldSize)} → {formatBytes(binary.newSize)}
          {:else}
            Size unknown
          {/if}
        </div>
        {#if compare && isOneVersion}
          <div class="hint">There is only one version, so there is nothing to compare.</div>
        {:else if compare}
          {@render compare()}
        {:else}
          <div class="hint">Binary content can't be shown or merged line by line.</div>
        {/if}
      </div>
    </div>
  {:else if text}
    {#if text.truncated}
      <div class="truncated" role="status">
        <span>Large diff: only the first 5,000 lines are shown.</span>
        <button type="button" onclick={() => onshowfull?.()} disabled={fullLoading}>
          {fullLoading ? "Reading…" : "Show full diff"}
        </button>
      </div>
    {/if}
    {#if text.hunks.length === 0}
      <p class="placeholder" tabindex="-1" data-focus-target>
        {view.ignoreSpaces ? "No changes other than spaces." : "No line changes (mode, rename or empty file)."}
        {#if view.ignoreSpaces}{@render spaces()}{/if}
      </p>
    {:else}
      <!-- The keys of the lines in it, which has the focus. -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class={["lines", wraps && "wraps"]} onkeydown={onLinesKeydown}>
        {#if mode === "unified" && wraps}
          <WrappedList bind:this={list} items={unified} row={unifiedRow} tabindex={0} label="Diff lines" />
        {:else if mode === "unified"}
          <VirtualList bind:this={list} items={unified} row={unifiedRow} rowHeight={ROW} overscan={20} horizontal tabindex={0} label="Diff lines" />
        {:else if wraps}
          <WrappedList bind:this={list} items={split} row={splitRow} tabindex={0} label="Diff lines, side by side" />
        {:else}
          <VirtualList bind:this={list} items={split} row={splitRow} rowHeight={ROW} overscan={20} tabindex={0} label="Diff lines, side by side" />
        {/if}
      </div>
    {/if}
  {/if}
</div>

<style>
  .bar {
    min-height: 48px;
    flex: none;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 10px;
    padding: 6px 20px;
    border-bottom: 1px solid var(--line);
  }
  .path {
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    color: var(--fg-1);
    white-space: nowrap;
    display: flex;
    flex: 1 1 180px;
    min-width: 0;
  }
  .path .folder,
  .path .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* The folder gives way first. */
  .path .folder {
    flex: 0 1000 auto;
    min-width: 0;
  }
  .path .name {
    color: var(--fg-0);
    font-weight: 500;
  }
  .grow {
    flex: 1;
  }
  .steps {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    padding: 7px 20px;
    border-bottom: 1px solid var(--line);
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .find-bar {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    padding: 7px 20px;
    border-bottom: 1px solid var(--line);
    background: var(--bg-1);
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .find-bar input {
    flex: 0 1 240px;
    min-width: 80px;
    padding: 6px 10px;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
  }
  .find-bar span {
    margin-inline-end: auto;
  }
  .code mark {
    border-radius: 2px;
    background: color-mix(in srgb, var(--volt) 34%, transparent);
    color: inherit;
  }
  .code mark.now {
    outline: 1px solid var(--volt-text);
  }
  .code .word {
    border-radius: 2px;
    font-weight: 600;
  }
  .deleted b.word {
    background: color-mix(in srgb, var(--diff-deleted) 26%, transparent);
  }
  .added b.word {
    background: color-mix(in srgb, var(--diff-added) 26%, transparent);
  }
  .find-bar button,
  .steps button {
    padding: 5px 10px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  .find-bar button:hover:not(:disabled),
  .steps button:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .find-bar button:disabled,
  .steps button:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
  .steps .gap {
    flex: 1;
  }
  .steps button[aria-pressed="true"] {
    background: var(--volt-soft);
    border-color: var(--volt-text);
    color: var(--volt-text);
  }
  .toggle {
    display: flex;
    flex: none;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 2px;
  }
  .toggle button {
    background: transparent;
    border: 0;
    border-radius: var(--r-xs);
    padding: 5px 10px;
    color: var(--fg-2);
    font-size: var(--fs-sm);
  }
  .toggle button[aria-pressed="true"] {
    background: var(--bg-4);
    color: var(--fg-0);
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding: 12px 0 0;
  }
  .body:focus-visible,
  [data-focus-target]:focus-visible,
  [data-focus-target]:focus {
    outline: 2px solid var(--volt-text);
    outline-offset: -2px;
  }
  .notice-slot {
    padding: 0 20px 12px;
    flex: none;
  }
  .placeholder {
    margin: 0;
    padding: 8px 20px;
    color: var(--fg-2);
  }
  .lines {
    flex: 1;
    min-height: 0;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 22px;
  }
  .hunk {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 100%;
    color: var(--fg-2);
    padding: 0 20px;
    white-space: pre;
  }
  .block-actions {
    display: flex;
    gap: 6px;
    font-family: var(--font-ui);
  }
  .block-actions button {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-xs);
    padding: 0 8px;
    color: var(--fg-0);
    font-size: var(--fs-xs);
    line-height: 18px;
  }
  .block-actions .danger {
    color: var(--err);
  }
  button.num {
    background: none;
    border: 0;
    padding: 0;
    font: inherit;
    text-align: start;
    cursor: pointer;
  }
  .picked {
    box-shadow: inset 4px 0 0 var(--volt-text);
  }
  .here {
    outline: 1px solid var(--volt-text);
    outline-offset: -1px;
  }
  .line {
    display: flex;
    padding: 0 20px;
    white-space: pre;
    color: var(--fg-1);
  }
  .num {
    width: 40px;
    flex: none;
    color: var(--fg-2);
    user-select: none;
  }
  .mark {
    width: 16px;
    flex: none;
    user-select: none;
  }
  .line.added,
  .half.added {
    background: var(--diff-added-soft);
    color: var(--diff-added-text);
  }
  .line.deleted,
  .half.deleted {
    background: var(--diff-deleted-soft);
    color: var(--diff-deleted-text);
  }
  .line.added .num,
  .half.added .num,
  .line.deleted .num,
  .half.deleted .num {
    color: inherit;
  }
  .line.noNewline {
    color: var(--fg-2);
    font-style: italic;
  }
  .pair {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    height: 100%;
  }
  .half {
    display: flex;
    padding: 0 12px 0 20px;
    white-space: pre;
    overflow: hidden;
    color: var(--fg-1);
  }
  .half.right {
    border-left: 1px solid var(--line);
  }
  .half .code {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .wraps .line,
  .wraps .half {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .wraps .code {
    flex: 1;
    min-width: 0;
  }
  .binary-card,
  .truncated {
    margin: 0 20px 12px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    background: var(--bg-1);
  }
  .binary-card {
    padding: 16px;
    display: flex;
    gap: 16px;
    align-items: center;
  }
  .tile {
    width: 44px;
    height: 44px;
    flex: none;
    border-radius: var(--r-sm);
    background: var(--bg-3);
    color: var(--fg-1);
    display: grid;
    place-items: center;
  }
  .binary-text {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .binary-title {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
  }
  .tag {
    border-radius: var(--r-xs);
    padding: 2px 6px;
    font-size: var(--fs-xs);
    font-weight: 600;
    background: var(--info-soft);
    color: var(--fg-0);
  }
  .sizes {
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    color: var(--fg-1);
  }
  .old-name {
    font-family: var(--font-mono);
    overflow-wrap: anywhere;
  }
  .hint {
    font-size: var(--fs-sm);
    color: var(--fg-2);
  }
  .truncated {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px 10px 16px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .truncated span {
    flex: 1;
  }
  .truncated button {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
</style>
