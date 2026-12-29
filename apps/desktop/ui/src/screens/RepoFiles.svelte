<script lang="ts">
  import { untrack } from "svelte";
  import * as api from "../lib/api";
  import AddRulesDialog from "../lib/components/AddRulesDialog.svelte";
  import { ignored } from "../lib/stores/ignored.svelte";
  import CopyRulesDialog from "../lib/components/CopyRulesDialog.svelte";
  import FreshCopyDialog from "../lib/components/FreshCopyDialog.svelte";
  import RuleCheckDialog from "../lib/components/RuleCheckDialog.svelte";
  import ProtectDialog from "../lib/components/ProtectDialog.svelte";
  import CreateFileDialog from "../lib/components/CreateFileDialog.svelte";
  import EmptyFoldersDialog from "../lib/components/EmptyFoldersDialog.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import LicenceDialog from "../lib/components/LicenceDialog.svelte";
  import NoRepository from "../lib/components/NoRepository.svelte";
  import { copyKey, copyPath, pathItems } from "../lib/copy";
  import { menuOn } from "../lib/menu";
  import { friendlyMessage } from "../lib/messages";
  import { explorerItem, openFile, openItem } from "../lib/outside";
  import { route } from "../lib/route.svelte";
  import { changes } from "../lib/stores/changes.svelte";
  import { repo } from "../lib/stores/repo.svelte";
  import { repoFiles } from "../lib/stores/repoFiles.svelte";
  import { toasts } from "../lib/stores/toast.svelte";
  import type { IgnoreReason, LicenceId, Protected, RepoFileId, RepoFilesView, RepoFileView, RulePreview, Unprotected } from "../lib/types";

  const FOR_GIT: RepoFileId[] = ["gitignore", "gitattributes"];
  const FOR_TEAM: RepoFileId[] = ["readme", "editorconfig", "license", "contributing", "codeowners"];
  /** Only worth a line when the repository has them. */
  const RARE: RepoFileId[] = ["gitmodules", "lfsconfig", "mailmap", "blameIgnoreRevs"];
  const WHAT: Partial<Record<RepoFileId, string>> = {
    gitignore: "Missing. Files that programs make by themselves show as new.",
    gitattributes: "Missing. Tells Git how to treat each type of file.",
    readme: "Missing. The first thing that people read.",
    editorconfig: "Missing. Keeps the code of everybody in the same shape.",
    license: "None. A private project normally has none.",
    contributing: "None. Tells new people how the team works.",
    codeowners: "None. Names who reviews which folder.",
  };
  /** Many repositories do well without these. */
  const OPTIONAL: RepoFileId[] = ["license", "contributing", "codeowners"];
  const SHOWN = 100;

  let view = $state<RepoFilesView | null>(null);
  let failed = $state<string | null>(null);
  let creating = $state<RepoFileView | null>(null);
  let choosing = $state(false);
  let keeping = $state(false);
  let licence = $state<{ id: LicenceId; year: number; holder: string } | null>(null);
  /** The rules offered in the dialog; null while it is closed. */
  let adding = $state<string[] | null>(null);
  /** Assets in Content that a rule hides: almost always a mistake. */
  let hiddenAssets = $state(0);
  /** Types that no rule protects, and those that the dialog offers. */
  let open = $state.raw<Unprotected[]>([]);
  let freshCopy: { open(): Promise<void> } | undefined = $state();
  let copyRules: { open(): Promise<void> } | undefined = $state();
  let ruleCheck: { open(): Promise<void> } | undefined = $state();
  let protecting = $state.raw<Unprotected[] | null>(null);
  let busy = $state(false);
  let stopDialog: HTMLDialogElement | undefined = $state();
  /** The files that the dialog names, and no others, stop being tracked. */
  let stopping = $state<string[]>([]);

  /** A file, a folder or a rule: one field asks for all of them. */
  let asked = $state("");
  let reason = $state<{ path: string; answer: IgnoreReason } | null>(null);
  let tried = $state<{ rule: string; met: RulePreview } | null>(null);
  let askError = $state<string | null>(null);
  let loads = 0;
  let askSeq = 0;

  const done = $derived(repoFiles.done);
  const found = $derived(reason?.answer.rule);
  const pick = (ids: RepoFileId[]) => ids.flatMap((id) => view?.files.filter((f) => f.id === id) ?? []);
  const rareFound = $derived(pick(RARE).filter((f) => f.state !== "missing"));
  const rareMissing = $derived(pick(RARE).filter((f) => f.state === "missing"));
  const count = (n: number, what = "file") => (n === 1 ? `1 ${what}` : `${n.toLocaleString("en")} ${what}s`);
  /** Rules go to the end of a `.gitignore` that is there. */
  const canAdd = $derived(view?.files.find((f) => f.id === "gitignore")?.state === "found");
  /** A list inside the repository, and not the one of this computer only. */
  const isHere = (source: string) => !/^([a-z]:|\/|~)/i.test(source) && !/(^|\/)info\/exclude$/.test(source);
  const text = (e: unknown) => friendlyMessage(api.toApiError(e));

  $effect(() => {
    void repo.opened;
    untrack(() => {
      view = null;
      creating = adding = licence = protecting = null;
      open = [];
      hiddenAssets = 0;
      choosing = keeping = false;
      busy = false;
      asked = "";
      forgetWhy();
      closeStop();
      if (repo.summary) void load();
    });
  });

  $effect(() =>
    changes.onExternalChange(() => {
      // Own work reads the files itself when it is done.
      if (!view || busy) return;
      void load();
      if (reason) void answer(reason.path);
    }),
  );

  async function load() {
    const mine = ++loads;
    failed = null;
    void repoFiles.check();
    try {
      const next = await api.repoFiles();
      if (mine !== loads) return;
      view = next;
      void lookForTypes(mine);
    } catch (e) {
      if (mine !== loads || api.isRefused(e)) return;
      if (view) toasts.error(e, { background: true });
      else failed = text(e);
    }
  }

  /** Asks git about every file, so it comes after the page. Without an answer there is only no button. */
  async function lookForTypes(mine: number) {
    const next = await api.unprotected().catch(() => []);
    if (mine === loads) open = next;
    const hidden = await api.ignoredFiles().catch(() => null);
    if (mine === loads) hiddenAssets = hidden?.assets ?? 0;
  }

  function note(f: RepoFileView): string {
    if (f.state === "missing") return WHAT[f.id] ?? "Missing.";
    if (f.state === "utf16") return "Git can't read this file: it is saved as UTF-16.";
    if (f.state === "wrongName") return `This file is called ${f.foundName}, so Git doesn't read it.`;
    if (f.state === "notAFile") return "A folder or a link has this name. Gate leaves it alone.";
    const found = f.foundName === f.name ? "Found." : `Found as ${f.foundName}.`;
    return f.id === "gitignore" ? [found, ...rulesNote()].join(" ") : found;
  }

  function showIgnored() {
    changes.filter = "";
    ignored.show();
    route.go("changes");
  }

  /** The usual rules that the .gitignore lacks, and why some of them are not offered. */
  function rulesNote(): string[] {
    const lacking = view?.missingRules.length ?? 0;
    const said = (view?.leftOutRules ?? []).map((r) => `${r.rule} is left out: it would hide what ${r.keeps} keeps.`);
    if (lacking > 0) said.unshift(`${lacking === 1 ? "1 usual rule is" : `${lacking} usual rules are`} not in it.`);
    if (hiddenAssets > 0) said.push(`${count(hiddenAssets, "asset")} in Content ${hiddenAssets === 1 ? "is" : "are"} ignored, which is almost always a mistake.`);
    return said;
  }

  const needsLook = (f: RepoFileView) =>
    f.state === "missing" ? !OPTIONAL.includes(f.id) : f.state !== "found";

  /** A file with a wrong name should be renamed first. */
  const canCreate = (f: RepoFileView) => f.state === "missing";

  /** A licence is a choice of its own, so its button does not say Create. */
  const verb = (f: RepoFileView) => (f.id === "license" ? "Choose" : "Create");

  function start(f: RepoFileView) {
    if (f.id === "license") choosing = true;
    else creating = f;
  }

  function onChosen(choice: NonNullable<typeof licence>) {
    choosing = false;
    licence = choice;
    creating = view?.files.find((f) => f.id === "license") ?? null;
  }

  function onAdded(count: number, text: string) {
    adding = null;
    repoFiles.done = count > 0 ? { what: "added", count, text } : null;
    forgetWhy();
    void load();
  }

  function onProtected(n: number, made: Protected) {
    protecting = null;
    repoFiles.done = made.added ? { what: "protected", count: n, text: made.added, created: made.created } : null;
    void load();
  }

  function onCreated(file: RepoFileView, written: string) {
    creating = null;
    repoFiles.done = { what: "created", file, text: written };
    forgetWhy();
    void load();
  }

  async function repair(file: RepoFileView) {
    if (busy) return;
    const here = repo.here();
    busy = true;
    try {
      const how = await api.repairRepoFile(file.id);
      if (here.isOpen()) repoFiles.done = { what: "repaired", file, how };
    } catch (e) {
      here.failed(e);
    } finally {
      if (here.isOpen()) {
        busy = false;
        forgetWhy();
        void load();
      }
    }
  }

  // Another screen asked for a file to be created.
  $effect(() => {
    const wanted = repoFiles.wanted;
    if (!view || wanted === null) return;
    const file = view.files.find((f) => f.id === wanted);
    untrack(() => {
      repoFiles.wanted = null;
      if (file && canCreate(file)) start(file);
    });
  });

  const said = $derived.by(() => {
    if (!done) return "";
    if (done.what === "created") return `Created ${done.file.name}.`;
    if (done.what === "kept") return `${done.folders.length === 1 ? "1 empty folder has" : `${done.folders.length} empty folders have`} a .gitkeep now.`;
    if (done.what === "copied") return `Added ${count(done.count, "rule")} from another repository.`;
    if (done.what === "removed") return `Removed line ${done.line} from .gitignore.`;
    if (done.what === "protected") return `Written for ${count(done.count, "type")}. Protection starts for your team when this is merged.`;
    if (done.what === "added") return `Added ${count(done.count, "rule")} to .gitignore.`;
    return done.how.kind === "renamed" ? `Renamed ${done.how.from} to ${done.file.name}.` : `Saved ${done.file.name} as UTF-8.`;
  });

  async function undo() {
    if (!done || busy) return;
    const here = repo.here();
    busy = true;
    try {
      await repoFiles.undo();
    } catch (e) {
      here.failed(e);
    } finally {
      if (here.isOpen()) {
        busy = false;
        forgetWhy();
        void load();
      }
    }
  }

  async function showInChanges() {
    const path = !done || done.what === "added" || done.what === "removed" || (done.what === "copied" && done.copied.ignore.text) ? ".gitignore" : done.what === "copied" ? ".gitattributes" : done.what === "protected" ? ".gitattributes" : done.what === "kept" ? `${done.folders[0]}/.gitkeep` : done.file.name;
    const here = repo.here();
    changes.filter = "";
    route.go("changes");
    // The status may not know the file yet.
    await changes.refresh();
    const entry = changes.view?.entries.find((e) => e.path === path);
    if (here.isOpen() && entry) changes.select({ path, side: entry.unstaged === null ? "staged" : "unstaged" });
  }

  function askStop() {
    stopping = [...(view?.trackedIgnored ?? [])];
    if (!stopDialog) return;
    if (typeof stopDialog.showModal === "function") stopDialog.showModal();
    else stopDialog.setAttribute("open", "");
  }

  function closeStop() {
    if (!stopDialog?.open) return;
    if (typeof stopDialog.close === "function") stopDialog.close();
    else stopDialog.removeAttribute("open");
  }

  async function stop() {
    if (busy) return;
    const here = repo.here();
    const paths = $state.snapshot(stopping);
    closeStop();
    busy = true;
    try {
      await api.stopTracking(paths);
      toasts.success(here.say(`${count(paths.length)} no longer tracked. Commit to make it final, or unstage in Changes to take it back.`));
    } catch (e) {
      here.failed(e);
    } finally {
      if (here.isOpen()) {
        busy = false;
        forgetWhy();
        void load();
      }
    }
  }

  /** Paths that begin with what was typed. */
  let paths = $state.raw<string[]>([]);
  async function suggest() {
    const typed = asked;
    // A rule is no path.
    const next = /[*?![\]#]/.test(typed) || typed === "" ? [] : await api.pathsLike(typed).catch(() => []);
    if (typed === asked) paths = next;
  }

  function forgetWhy() {
    askSeq++;
    reason = tried = askError = null;
  }

  /** Only a rule can look like this; everything else may be the name of a file. */
  const isRule = (text: string) => /^[!/]|[*?[]/.test(text);

  async function ask(e: SubmitEvent) {
    e.preventDefault();
    forgetWhy();
    const wanted = asked.trim();
    if (wanted) await (isRule(wanted) ? tryRule(wanted) : answer(wanted.replaceAll("\\", "/")));
  }

  /** The answer before stays on screen until the new one is there. */
  async function answer(wanted: string) {
    const mine = ++askSeq;
    try {
      const next = await api.whyIgnored(wanted);
      if (mine !== askSeq) return;
      reason = { path: wanted, answer: next };
      tried = askError = null;
      // It can be meant as a rule too, such as a folder that is not hidden yet.
      if (next.rule || next.tracked) return;
      const met = await api.previewRules(wanted);
      if (mine === askSeq && met.hidden.total > 0) tried = { rule: wanted, met };
    } catch (err) {
      if (mine !== askSeq || reason?.path === wanted) return;
      reason = null;
      askError = text(err);
    }
  }

  async function tryRule(rule: string) {
    const mine = ++askSeq;
    try {
      const met = await api.previewRules(rule);
      if (mine === askSeq) tried = { rule, met };
    } catch (err) {
      if (mine === askSeq) askError = text(err);
    }
  }

  function onNameKeydown(e: KeyboardEvent, path: string) {
    const copy = copyKey(e);
    if (!copy) return;
    e.preventDefault();
    copyPath(path, copy === "full");
  }

  let main: HTMLElement | undefined = $state();

  $effect(() => {
    if (!main) return;
    return menuOn(main, "[data-file]", (row) => {
      const path = row.dataset.file!;
      return {
        items: [
          openItem(path),
          explorerItem(path),
          "line",
          ...pathItems(path),
        ],
      };
    });
  });
</script>

{#snippet list(source: string)}
  <!-- A folder of this computer says nothing to anybody else, and may hold a name. -->
  {#if /(^|\/)info\/exclude$/.test(source)}
    <bdi class="mono" dir="ltr">.git/info/exclude</bdi> (only on this computer)
  {:else if /^([a-z]:|\/|~)/i.test(source)}
    your own list for all repositories
  {:else}
    <bdi class="mono" dir="ltr">{source}</bdi>
  {/if}
{/snippet}

{#snippet rows(title: string, files: RepoFileView[])}
  <section class="group">
    <h2>{title}</h2>
    <ul>
      {#each files as f (f.id)}
        <li data-file={f.state === "missing" ? undefined : (f.foundName ?? f.name)}>
          <span class={["state", needsLook(f) && "look"]} aria-hidden="true">
            <Icon name={f.state === "found" ? "check" : needsLook(f) ? "alert" : "file"} size={14} />
          </span>
          <span class="text">{#if f.state === "missing"}<bdi class="mono" dir="ltr">{f.name}</bdi>{:else}<button
              type="button"
              class="name"
              title="Open {f.foundName ?? f.name}"
              onclick={() => void openFile(f.foundName ?? f.name)}
              onkeydown={(e) => onNameKeydown(e, f.foundName ?? f.name)}><bdi class="mono" dir="ltr">{f.name}</bdi></button>{/if}<span class="note">{note(f)}</span></span>
          {#if canCreate(f)}
            <button type="button" aria-label={`${verb(f)} ${f.name}`} disabled={busy} onclick={() => start(f)}>{verb(f)}…</button>
          {:else if f.state === "wrongName"}
            <button type="button" aria-label={`Rename ${f.foundName} to ${f.name}`} disabled={busy} onclick={() => void repair(f)}>Rename</button>
          {:else if f.state === "utf16"}
            <button type="button" aria-label={`Save ${f.name} as UTF-8`} disabled={busy} onclick={() => void repair(f)}>Save as UTF-8</button>
          {:else if f.id === "gitignore" && f.state === "found" && (view?.missingRules.length ?? 0) > 0}
            <button type="button" aria-label="Add rules to .gitignore" disabled={busy} onclick={() => (adding = [...(view?.missingRules ?? [])])}>Add rules…</button>
          {/if}
          {#if f.id === "gitignore" && f.state === "found"}
            <button type="button" disabled={busy} onclick={showIgnored}>Show ignored files</button>
            <button type="button" disabled={busy} onclick={() => void ruleCheck?.open()}>Check rules…</button>
          {/if}
          {#if f.id === "gitattributes" && (f.state === "found" || f.state === "missing") && open.length > 0}
            <button type="button" disabled={busy} onclick={() => (protecting = open)}>Protect file types…</button>
          {/if}
        </li>
      {/each}
    </ul>
  </section>
{/snippet}

{#if !repo.summary}
  <NoRepository icon="file" body="Open a repository to see the files that tell Git and your team how it works." />
{:else}
  <div class="screen">
    <header>
      <h1>Repository files</h1>
      <p>The files that tell Git and your team how <bdi>{repo.summary.name}</bdi> works. Gate commits none of them by itself.</p>
    </header>
    {#if failed && !view}
      <div class="failed" role="alert">
        <span>{failed}</span>
        <button type="button" onclick={() => void load()}>Try again</button>
      </div>
    {:else if !view}
      <p class="failed note">Looking at the files…</p>
    {:else}
      <div class="body">
        <div class="main" bind:this={main}>
          {#if done}
            <div class="alert done" role="status">
              <span class="text">
                {said} It is not committed.
              </span>
              <button type="button" disabled={busy} onclick={() => void undo()}>Undo</button>
              <button type="button" onclick={() => void showInChanges()}>Show in Changes</button>
            </div>
          {/if}
          {#if view.trackedIgnored.length > 0}
            <div class="alert">
              <span class="text">
                <b>
                  {count(view.trackedIgnored.length)}
                  {view.trackedIgnored.length === 1 ? "is in Git although a rule ignores it." : "are in Git although a rule ignores them."}
                </b>
                <span class="note">Git keeps following a file that was committed before the rule.</span>
              </span>
              <button type="button" disabled={busy} onclick={askStop}>Stop tracking…</button>
            </div>
          {/if}
          {@render rows("Git reads these", [...pick(FOR_GIT), ...rareFound])}
          {@render rows("For your team", pick(FOR_TEAM))}
          {#if view.ownRules.length > 0}
            <details class="own">
              <summary>{count(view.ownRules.length, "rule")} only on this computer</summary>
              <p class="note">They stand in <bdi class="mono" dir="ltr">.git/info/exclude</bdi>. Your team does not get them.</p>
              <ul>
                {#each view.ownRules.slice(0, SHOWN) as r, i (i)}<li><bdi class="mono" dir="ltr">{r}</bdi></li>{/each}
                {#if view.ownRules.length > SHOWN}<li>and {(view.ownRules.length - SHOWN).toLocaleString("en")} more</li>{/if}
              </ul>
            </details>
          {/if}
          <p class="note keep">
            <span>Ignored files stay on your computer. Some of them may be needed.</span>
            <button type="button" onclick={() => void freshCopy?.open()}>What would a fresh copy lack?</button>
          </p>
          <p class="note keep">
            <span>Another repository of yours may have rules that this one lacks.</span>
            <button type="button" disabled={busy} onclick={() => void copyRules?.open()}>Copy rules…</button>
          </p>
          <p class="note keep">
            <span>Git keeps no empty folders, so your team does not get them.</span>
            <button type="button" disabled={busy} onclick={() => (keeping = true)}>Keep empty folders…</button>
          </p>
          {#if rareMissing.length > 0}
            <p class="note">Not in this repository, and not needed: {rareMissing.map((f) => f.name).join(", ")}</p>
          {/if}
        </div>
        <aside>
          <form onsubmit={ask}>
            <h2>Try a file or a rule</h2>
            <label for="try">File, folder or rule</label>
            <div class="line">
              <input id="try" class="mono" dir="ltr" spellcheck="false" autocomplete="off" list="try-paths" bind:value={asked} oninput={() => {
                forgetWhy();
                void suggest();
              }} />
              <datalist id="try-paths">
                {#each paths as p (p)}<option value={p}></option>{/each}
              </datalist>
              <button type="submit">Try</button>
            </div>
            <div class="answer" aria-live="polite">
              {#if askError}
                <span class="error">{askError}</span>
              {:else if !reason && !tried}
                A file: which line hides it. A rule: what it would hide. Nothing is written.
              {/if}
              {#if reason}
                {#if !found}
                  <span>No rule hides it.</span>
                {:else if !found.ignores}
                  <span>Line {found.line} of {@render list(found.source)} keeps it visible.</span>
                {:else if reason.answer.tracked}
                  <span>It is in Git already, so line {found.line} of {@render list(found.source)} does nothing for it.</span>
                {:else}
                  <b>Ignored by line {found.line} of {@render list(found.source)}</b>
                {/if}
                {#if found}
                  <code dir="ltr">{found.pattern}</code>
                  {#if isHere(found.source)}
                    <button type="button" onclick={() => void openFile(found.source)}>Open <bdi dir="ltr">{found.source}</bdi></button>
                  {/if}
                {/if}
              {/if}
              {#if tried}
                {@const { hidden, tracked } = tried.met}
                <b>{reason ? "As a rule it would hide" : "Would hide"} {count(hidden.total, "new file")}</b>
                {#each hidden.paths.slice(0, 2) as p (p)}<bdi class="mono" dir="ltr">{p}</bdi>{/each}
                {#if hidden.total > 2}<span>and {(hidden.total - 2).toLocaleString("en")} more</span>{/if}
                <span>
                  {#if tracked.total === 0}
                    No file that is already in Git matches.
                  {:else if tracked.total === 1}
                    1 file that is already in Git matches too. The rule does nothing for it.
                  {:else}
                    {count(tracked.total)} that are already in Git match too. The rule does nothing for them.
                  {/if}
                </span>
                {#if hidden.total > 0 && canAdd}
                  <button type="button" disabled={busy} onclick={() => (adding = [tried!.rule])}>Add to .gitignore…</button>
                {/if}
              {/if}
            </div>
          </form>
        </aside>
      </div>
    {/if}
  </div>
{/if}

<CreateFileDialog
  file={creating}
  projects={view?.projects ?? []}
  first={view?.kind ?? "empty"}
  {licence}
  onclose={() => (creating = null)}
  oncreated={onCreated}
/>

<LicenceDialog open={choosing} onclose={() => (choosing = false)} onchoose={onChosen} />
<EmptyFoldersDialog
  open={keeping}
  onclose={() => (keeping = false)}
  onkept={(folders) => {
    keeping = false;
    repoFiles.done = folders.length > 0 ? { what: "kept", folders } : null;
  }}
/>
<FreshCopyDialog bind:this={freshCopy} />
<CopyRulesDialog
  bind:this={copyRules}
  ondone={(n, copied) => {
    repoFiles.done = { what: "copied", count: n, copied };
    forgetWhy();
    void load();
  }}
/>
<RuleCheckDialog
  bind:this={ruleCheck}
  onremoved={(line, removed) => {
    repoFiles.done = { what: "removed", line, removed };
    forgetWhy();
    void load();
  }}
/>
<ProtectDialog types={protecting} onclose={() => (protecting = null)} ondone={onProtected} />
<AddRulesDialog rules={adding} onclose={() => (adding = null)} onadded={onAdded} />

<dialog bind:this={stopDialog} class="stop" aria-labelledby="stop-title">
  <h2 id="stop-title">Stop tracking {count(stopping.length)}?</h2>
  <p>
    {stopping.length === 1 ? "It stays on your computer." : "They stay on your computer."}
    <b>
      {stopping.length === 1
        ? "For everybody else it is deleted at their next pull."
        : "For everybody else they are deleted at their next pull."}
    </b>
    Older versions stay in the history.
  </p>
  <ul>
    {#each stopping.slice(0, SHOWN) as p (p)}<li><bdi class="mono" dir="ltr">{p}</bdi></li>{/each}
    {#if stopping.length > SHOWN}<li>and {(stopping.length - SHOWN).toLocaleString("en")} more</li>{/if}
  </ul>
  <p>This is only staged. Until you commit, Unstage takes it back.</p>
  <div class="actions">
    <button type="button" onclick={closeStop}>Cancel</button>
    <button type="button" class="danger" onclick={() => void stop()}>Stop tracking</button>
  </div>
</dialog>

<style>
  .screen {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  header {
    padding: 20px 28px 16px;
    border-bottom: 1px solid var(--line);
  }
  h1 {
    margin: 0 0 4px;
    font-family: var(--font-display);
    font-size: var(--fs-2xl);
    font-weight: 750;
    line-height: 1.1;
    letter-spacing: -0.02em;
  }
  header p {
    margin: 0;
    color: var(--fg-1);
  }
  h2 {
    margin: 0 0 8px;
    font-size: var(--fs-md);
    font-weight: 600;
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 340px;
    align-items: start;
    gap: 24px;
    padding: 20px 28px 40px;
  }
  .main,
  aside {
    display: grid;
    gap: 20px;
    min-width: 0;
  }
  .failed {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 0;
    padding: 20px 28px;
  }
  .keep {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .keep span {
    flex: 1;
  }
  .own summary {
    font-size: var(--fs-sm);
    cursor: pointer;
  }
  .own .note {
    margin: 8px 0;
  }
  .own ul {
    margin: 0;
    padding-inline-start: 18px;
  }
  .group ul,
  .stop ul {
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--bg-1);
  }
  .group li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 14px;
    border-top: 1px solid var(--line);
  }
  li:first-child {
    border-top: 0;
  }
  .state {
    flex: none;
    display: grid;
    color: var(--fg-1);
  }
  .name {
    justify-self: start;
    max-width: 100%;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: start;
    overflow-wrap: anywhere;
  }
  .name:hover {
    background: none;
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .state.look {
    color: var(--warn-text);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: grid;
    gap: 2px;
    font-size: var(--fs-sm);
  }
  .mono {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
  .note {
    margin: 0;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    line-height: 1.45;
  }
  .alert {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 14px;
    border: 1px solid var(--warn-text);
    border-radius: var(--r-md);
    background: var(--bg-1);
  }
  .alert.done {
    border-color: var(--line-2);
  }
  label {
    display: block;
    margin-bottom: 5px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    font-weight: 600;
  }
  .line {
    display: flex;
    gap: 8px;
    margin-bottom: 8px;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--line-3);
    border-radius: var(--r-sm);
    background: var(--bg-0);
    color: var(--fg-0);
  }
  .answer {
    display: grid;
    gap: 6px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    line-height: 1.45;
  }
  .answer button {
    justify-self: start;
  }
  .answer b {
    color: var(--fg-0);
  }
  .answer code {
    padding: 6px 9px;
    border-radius: var(--r-xs);
    background: var(--bg-3);
    color: var(--fg-0);
    font-size: 12px;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .error {
    color: var(--err);
  }
  button {
    flex: none;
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
  .stop {
    box-sizing: border-box;
    width: min(540px, calc(100vw - 48px));
    padding: 20px;
    background: var(--bg-1);
    color: var(--fg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
  }
  .stop::backdrop {
    background: var(--overlay);
  }
  .stop p {
    margin: 0 0 14px;
    color: var(--fg-1);
    line-height: 1.5;
  }
  .stop p b {
    color: var(--fg-0);
  }
  .stop ul {
    max-height: 200px;
    margin-bottom: 14px;
    overflow: auto;
  }
  .stop li {
    padding: 7px 12px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-sm);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  /* On the ground of other buttons the red is too faint in light. */
  .danger,
  .danger:hover:not(:disabled) {
    background: var(--bg-2);
    border-color: var(--err);
    color: var(--err);
    font-weight: 600;
  }
</style>
