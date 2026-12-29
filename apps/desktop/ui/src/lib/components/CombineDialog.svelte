<script lang="ts">
  import { tick, untrack } from "svelte";
  import { combineVersions } from "../api";
  import { firstClick } from "../clicks";
  import { exactTime, formatBytes, historyDate, splitPath } from "../format";
  import { route } from "../route.svelte";
  import { changes } from "../stores/changes.svelte";
  import { howFar } from "../progress";
  import { sync } from "../stores/sync.svelte";
  import { toasts } from "../stores/toast.svelte";
  import type { CombineView, FileVersion, MergeVersions } from "../types";

  /** Rows shown before "and N more". */
  const SHOWN_COMMITS = 3;
  const SHOWN_FILES = 2;
  /** More than this is not drawn at once. */
  const MOST = 200;

  let dialog: HTMLDialogElement | undefined = $state();
  let first: HTMLButtonElement | undefined = $state();
  /** What the dialog shows: stays while it closes. */
  let plan = $state<CombineView | null>(null);
  let allCommits = $state(false);
  let allFiles = $state(false);

  /** Set when another branch comes in, and not the server's side of this one. */
  let from = $state<string | null>(null);
  const place = $derived(from ?? "the server");
  const verb = $derived(from ? "Update" : "Combine");
  const doing = $derived(from ? "Updating…" : "Combining…");

  const count = (n: number, one: string, many = `${one}s`) => (n === 1 ? `1 ${one}` : `${n} ${many}`);
  const stops = $derived((plan?.both.length ?? 0) > 0);
  /** git tells the names apart, Windows does not: git's own merge would lose one. */
  const sameName = $derived(plan?.both.some((f) => f.yours !== null) ?? false);
  const choosing = $derived(stops && (plan?.choosable ?? false));
  const open = $derived(plan?.both.filter((f) => !sync.choices[f.path]).length ?? 0);
  /** Who made the two versions, and how large they are: comes after the dialog. */
  let versions = $state<Record<string, MergeVersions>>({});
  const about = (v: FileVersion | undefined, mine: boolean) =>
    v === undefined
      ? ""
      : `${mine ? "You" : v.authorName || "Unknown"}, ${v.time ? historyDate(v.time) : ""} · ${v.size === null ? "deleted" : formatBytes(v.size)}`;

  async function readVersions(of: CombineView) {
    for (const { path } of of.both.slice(0, MOST)) {
      if (plan !== of && sync.plan?.ours !== of.ours) return;
      const found = await combineVersions(of.ours, of.theirs, path).catch(() => null);
      if (found) versions[path] = found;
    }
  }
  const dirty = $derived(!stops && (plan?.inTheWay.length ?? 0) > 0);
  const commits = $derived(plan?.commits.slice(0, allCommits ? MOST : SHOWN_COMMITS) ?? []);
  const files = $derived(plan?.files.slice(0, allFiles ? MOST : SHOWN_FILES) ?? []);
  /** Only a pull knows how to go past open changes. */
  const canPull = $derived(!from && plan?.oursCount === 0);
  const command = $derived(`git merge ${plan?.upstream ?? ""}`);
  const namesIn = (files: CombineView["both"] | undefined) => [...new Set(files?.map((f) => f.authorName).filter(Boolean))];
  const authors = $derived(namesIn(plan?.both));
  /** Who else changed the files with open changes. */
  const others = $derived(namesIn(plan?.inTheWay));

  $effect(() => {
    const next = sync.plan;
    untrack(() => {
      if (!dialog) return;
      if (next) {
        plan = next;
        from = sync.from;
        allCommits = false;
        allFiles = false;
        versions = {};
        if (next.choosable) void readVersions(next);
        if (dialog.open) return;
        if (typeof dialog.showModal === "function") dialog.showModal();
        else dialog.setAttribute("open", "");
        // The buttons are drawn only now that there is a plan.
        void tick().then(() => first?.focus());
      } else if (dialog.open) {
        if (typeof dialog.close === "function") dialog.close();
        else dialog.removeAttribute("open");
      }
    });
  });

  /** Closing never stops a combine that is at work: Cancel does. */
  function close() {
    if (!sync.combining) sync.plan = null;
  }

  function showFile() {
    const path = plan?.inTheWay[0]?.path;
    const entry = changes.view?.entries.find((e) => e.path === path);
    close();
    changes.filter = "";
    if (entry) changes.select({ path: entry.path, side: entry.unstaged === null && !entry.conflicted ? "staged" : "unstaged" });
    route.go("changes");
  }

  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      toasts.success("Copied");
    } catch {
      toasts.error({ message: "The command could not be copied. Select it and press Ctrl C." });
    }
  }
</script>

<dialog
  bind:this={dialog}
  class="combine"
  aria-labelledby="combine-title"
  aria-busy={sync.combining}
  oncancel={(e) => {
    if (sync.combining) e.preventDefault();
  }}
  onclose={close}
>
  {#if plan && sameName}
    <h2 id="combine-title">Gate can't combine these</h2>
    <p>
      {plan.both.length === 1 ? "A name" : `${plan.both.length} names`} from {place} and {plan.both.length === 1 ? "one" : "some"}
      of yours differ only in capital letters. Windows takes them for one file. Gate did not change anything.
    </p>
    <h3>{from ? `In ${from}` : "On the server"}</h3>
    <ul>
      {#each plan.both.slice(0, MOST) as f (f.path)}
        <li>
          <bdi class="mono" dir="ltr">{f.path}</bdi>
          <span title={exactTime(f.time)}>
            yours is <bdi dir="ltr">{f.yours}</bdi>
            {#if f.authorName}· <bdi>{f.authorName}</bdi>{/if}
          </span>
        </li>
      {/each}
    </ul>
    <p>Give yours another name, commit, and {from ? "try" : "pull"} again.</p>
    <div class="actions">
      <button type="button" bind:this={first} onclick={close}>Close</button>
    </div>
  {:else if plan && choosing}
    <h2 id="combine-title">{from ? `Update ${plan.branch} from` : "Combine with"} {plan.upstream}</h2>
    <p>
      You have {count(plan.oursCount, "commit")} that {plan.oursCount === 1 ? "is" : "are"} not {from ? "in" : "on"} {place}, and it has
      {plan.theirsCount} that you don’t have. Nothing changes until you press {verb}.
    </p>
    <p>
      {plan.both.length === 1 ? "1 file was" : `${plan.both.length} files were`} changed on both sides. Choose which version
      stays. The other one stays in the history.
    </p>
    <div class="vers">
      {#each plan.both as f (f.path)}
        <fieldset class="ver" disabled={sync.combining}>
          <legend><bdi class="mono" dir="ltr">{splitPath(f.path).name}</bdi> <span><bdi dir="ltr">{splitPath(f.path).folder}</bdi></span></legend>
          {#each [["mine", "Mine"], ["theirs", `From ${place}`]] as const as [side, label] (side)}
            <label class={{ on: sync.choices[f.path] === side }}>
              <input
                type="radio"
                name={f.path}
                checked={sync.choices[f.path] === side}
                onchange={() => (sync.choices[f.path] = side)}
              />
              <b>{label}</b><span>{about(versions[f.path]?.[side], side === "mine")}</span>
            </label>
          {/each}
        </fieldset>
      {/each}
    </div>
    <p class="fine" role="status">
      {open === 0 ? "Every file has a version." : `Choose a version for ${open} more ${open === 1 ? "file" : "files"}.`}
    </p>
    <div class="actions">
      <button
        type="button"
        bind:this={first}
        disabled={sync.cancelling}
        onclick={() => (sync.combining ? void sync.cancel() : close())}
      >
        Cancel
      </button>
      <button type="button" class="go" disabled={sync.combining || open > 0} onclick={() => void sync.combine()}>
        {sync.combining ? (sync.progress ? howFar(sync.progress) : doing) : verb}
      </button>
    </div>
  {:else if plan && stops}
    <h2 id="combine-title">Gate can't combine these</h2>
    <p>
      {plan.both.length === 1 ? "One file was" : `${plan.both.length} files were`} changed by you and {from ? "in" : "on"} {place}. Gate
      did not change anything.
    </p>
    <h3>Changed on both sides</h3>
    <ul>
      {#each plan.both.slice(0, MOST) as f (f.path)}
        <li>
          <bdi class="mono" dir="ltr">{f.path}</bdi>
          {#if f.authorName}
            <span title={exactTime(f.time)}>you, and <bdi>{f.authorName}</bdi> · {historyDate(f.time)}</span>
          {/if}
        </li>
      {/each}
    </ul>
    <p>
      A map or an asset can't be joined line by line: one of the two has to be done again.
      {#if authors.length > 0 && authors.length <= 3}Talk to <bdi>{authors.join(", ")}</bdi> first.{/if}
      To go on in a terminal, in this folder:
    </p>
    <pre class="mono">{command}</pre>
    <div class="actions">
      <button type="button" bind:this={first} onclick={close}>Close</button>
      <button type="button" onclick={() => void copy()}>Copy command</button>
    </div>
  {:else if plan && dirty}
    {@const one = plan.inTheWay.length === 1 ? plan.inTheWay[0] : null}
    <h2 id="combine-title">You and {place} both changed {one ? "one file" : `${plan.inTheWay.length} files`}</h2>
    <p>
      {#if one}
        <bdi dir="ltr">{splitPath(one.path).name}</bdi> has changes that you have not committed.
        {#if one.authorName}<bdi>{one.authorName}</bdi> changed it {from ? "in" : "on"} {place} too.{:else}It changed {from ? "in" : "on"} {place} too.{/if}
      {:else}
        {plan.inTheWay.length} files have changes that you have not committed. They changed {from ? "in" : "on"} {place} too.
      {/if}
      Gate did not change anything.{#if from}{" "}Commit your changes or discard them, then try again.{/if}
    </p>
    <h3>Not committed here, and changed {from ? "in" : "on"} {place}</h3>
    <ul>
      {#each plan.inTheWay.slice(0, MOST) as f (f.path)}
        <li>
          <bdi class="mono" dir="ltr">{f.path}</bdi>
          {#if f.authorName}<span title={exactTime(f.time)}><bdi>{f.authorName}</bdi> · {historyDate(f.time)}</span>{/if}
        </li>
      {/each}
    </ul>
    <p>
      Only one version {one ? "" : "of each "}can stay.
      {#if others.length > 0 && others.length <= 3}Talk to <bdi>{others.join(", ")}</bdi> before you go on.{/if}
      {#if canPull}If you take the server’s version, Gate keeps yours for 14 days.{/if}
    </p>
    <div class="actions">
      <button type="button" bind:this={first} onclick={close}>{canPull ? "Cancel" : "Close"}</button>
      {#if canPull}
        <button type="button" onclick={firstClick(() => void sync.pullChoosing("mine"))}>Keep mine</button>
        <button type="button" onclick={firstClick(() => void sync.pullChoosing("theirs"))}>Take the server’s version</button>
      {/if}
      <button type="button" onclick={showFile}>Show {plan.inTheWay.length === 1 ? "the file" : "the first file"}</button>
    </div>
  {:else if plan}
    {#if from}
      <h2 id="combine-title">Update {plan.branch} from {from}</h2>
      <p>
        {#if plan.oursCount === 0}
          <bdi>{plan.branch}</bdi> has no commits of its own, so it only moves on. Nothing is pushed.
        {:else}
          Gate makes one new commit that joins the two. Your {count(plan.oursCount, "commit")} and the {plan.theirsCount} from
          <bdi>{from}</bdi> stay as they are. Nothing is pushed.
        {/if}
      </p>
    {:else}
      <h2 id="combine-title">You and the server both have new commits</h2>
      <p>
        Combine makes one new commit that joins the two. Your {count(plan.oursCount, "commit")} and the {plan.theirsCount} from
        the server stay as they are. Nothing is pushed.
      </p>
    {/if}
    <h3>{count(plan.theirsCount, "commit")} {plan.theirsCount === 1 ? "comes" : "come"} from {place}</h3>
    <ul>
      {#each commits as c (c.id)}
        <li>
          <bdi class="mono">{c.summary}</bdi>
          <span title={exactTime(c.time)}><bdi>{c.authorName}</bdi> · {historyDate(c.time)}</span>
        </li>
      {/each}
      {#if plan.theirsCount > commits.length}
        <li>
          {#if !allCommits}
            <button type="button" class="more" onclick={() => (allCommits = true)}>and {plan.theirsCount - commits.length} more</button>
          {:else}
            <span>and {plan.theirsCount - commits.length} older ones</span>
          {/if}
        </li>
      {/if}
    </ul>
    {#if plan.files.length > 0}
      <h3>{plan.files.length === 1 ? "1 file changes" : `${plan.files.length} files change`}</h3>
      <ul>
        {#each files as path (path)}
          <li><bdi class="mono" dir="ltr">{path}</bdi></li>
        {/each}
        {#if plan.files.length > files.length}
          <li>
            {#if !allFiles}
              <button type="button" class="more" onclick={() => (allFiles = true)}>and {plan.files.length - files.length} more</button>
            {:else}
              <span>and {plan.files.length - files.length} more</span>
            {/if}
          </li>
        {/if}
      </ul>
      <p class="fine">None of them is a file that you changed.</p>
    {:else}
      <p class="fine">No file in the folder changes.</p>
    {/if}
    <div class="actions">
      <button
        type="button"
        bind:this={first}
        disabled={sync.cancelling}
        onclick={() => (sync.combining ? void sync.cancel() : close())}
      >
        Cancel
      </button>
      <button type="button" class="go" disabled={sync.combining} onclick={() => void sync.combine()}>
        {sync.combining ? (sync.progress ? howFar(sync.progress) : doing) : verb}
      </button>
    </div>
  {/if}
</dialog>

<style>
  .combine {
    box-sizing: border-box;
    width: min(540px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .combine::backdrop {
    background: var(--overlay);
  }
  h2 {
    margin: 0 0 8px;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
  }
  p {
    margin: 0 0 14px;
    color: var(--fg-1);
    line-height: 1.5;
  }
  h3 {
    margin: 0 0 4px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  ul {
    list-style: none;
    margin: 0 0 14px;
    padding: 2px 12px;
    max-height: 200px;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--bg-0);
  }
  li {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 14px;
    padding: 7px 0;
    border-top: 1px solid var(--line);
  }
  li:first-child {
    border-top: 0;
  }
  li > .mono {
    min-width: 0;
    overflow-wrap: anywhere;
    font-size: var(--fs-sm);
  }
  li > span {
    flex: none;
    max-width: 45%;
    overflow-wrap: anywhere;
    color: var(--fg-2);
    font-size: var(--fs-xs);
  }
  .vers {
    max-height: 300px;
    margin: 0 0 14px;
    overflow-y: auto;
  }
  .ver {
    min-width: 0;
    margin: 0 0 12px;
    padding: 0;
    border: 0;
  }
  legend {
    margin-bottom: 6px;
    padding: 0;
    overflow-wrap: anywhere;
  }
  legend span {
    color: var(--fg-2);
    font-size: var(--fs-xs);
  }
  .ver label {
    display: flex;
    align-items: baseline;
    gap: 8px;
    padding: 8px 12px;
    border: 1px solid var(--line-2);
    background: var(--bg-2);
  }
  .ver label + label {
    border-top: 0;
  }
  .ver label.on {
    background: var(--bg-3);
  }
  .ver label span {
    margin-inline-start: auto;
    color: var(--fg-2);
    font-size: var(--fs-xs);
  }
  .ver input {
    accent-color: var(--volt);
  }
  .fine {
    font-size: var(--fs-sm);
  }
  pre {
    margin: 0 0 16px;
    padding: 8px 12px;
    overflow-x: auto;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--bg-0);
    font-size: var(--fs-sm);
    user-select: text;
  }
  .more {
    padding: 0;
    border: 0;
    background: none;
    color: var(--volt-text);
    font-size: var(--fs-sm);
    font-weight: 600;
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .actions button {
    padding: 6px 12px;
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  .actions button:hover:not(:disabled) {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .actions button:disabled {
    color: var(--fg-2);
    cursor: not-allowed;
  }
  .actions .go,
  .actions .go:hover:not(:disabled) {
    background: var(--grad-volt);
    border-color: transparent;
    color: var(--volt-ink);
    font-weight: 600;
  }
  .actions .go:disabled {
    background: var(--bg-2);
  }
</style>
