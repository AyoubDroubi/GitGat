<script lang="ts">
  import { onMount, tick } from "svelte";
  import { route } from "../route.svelte";
  import { branches } from "../stores/branches.svelte";
  import { changes } from "../stores/changes.svelte";
  import { repo } from "../stores/repo.svelte";
  import { sync } from "../stores/sync.svelte";

  let {
    anchor,
    onclose,
  }: {
    /** The button that it hangs under. */
    anchor: HTMLElement;
    /** `back`: the button gets the focus again. */
    onclose: (back: boolean) => void;
  } = $props();

  type Row = { label: string; note?: string; name?: boolean; current?: boolean; switches?: boolean; run: () => void };
  type Part = { title: string | null; rows: Row[] };

  const id = $props.id();
  let query = $state("");
  let active = $state(0);
  let box: HTMLDivElement | undefined = $state();
  let input: HTMLInputElement | undefined = $state();
  const place = anchor.getBoundingClientRect();

  const why = $derived(
    sync.waiting ??
      (branches.busy
        ? "Wait until the change to the branches is done"
        : changes.gitLocked
          ? "git can't switch until the file index.lock is gone: see Changes"
          : null),
  );

  async function go(work: () => Promise<boolean>) {
    onclose(true);
    const here = repo.here();
    // Why it was refused, and what to do, stands there.
    if (!(await work()) && here.isOpen() && branches.blocked) route.go("branches");
  }

  function newBranch(name: string) {
    onclose(false);
    branches.wanted = name;
    route.go("branches");
  }

  const local = (name: string): Row | null => {
    const branch = branches.local.find((b) => b.name === name);
    if (!branch) return null;
    const { ahead, behind, isHead } = branch;
    const note = isHead ? "Current" : [behind > 0 && `↓ ${behind}`, ahead > 0 && `↑ ${ahead}`].filter(Boolean).join(" ");
    return { label: name, note, name: true, current: isHead, switches: true, run: () => (isHead ? onclose(true) : void go(() => branches.switchTo(name))) };
  };

  const parts = $derived.by((): Part[] => {
    const head = branches.local.find((b) => b.isHead)?.name;
    const recent = [...new Set([head, ...branches.recent])].flatMap((name) => (name && local(name)) || []);
    const rest = [
      ...branches.local.filter((b) => !recent.some((r) => r.label === b.name)).flatMap((b) => local(b.name) ?? []),
      ...branches.untracked.map((r): Row => ({ label: r.name, note: r.authorName, name: true, switches: true, run: () => void go(() => branches.checkout(r.name)) })),
    ];
    const text = query.trim();
    const all: Row = { label: "All branches", run: () => (onclose(false), route.go("branches")) };
    if (!text) {
      return [
        { title: "Recent", rows: recent },
        { title: "All", rows: rest },
        { title: null, rows: [{ label: "New branch…", run: () => newBranch("") }, all] },
      ];
    }
    const found = [...recent, ...rest].filter((r) => r.label.toLowerCase().includes(text.toLowerCase()));
    return [
      { title: found.length === 0 ? `No branch with “${text}” in its name.` : "Found", rows: found },
      { title: null, rows: [{ label: `New branch “${text}”…`, run: () => newBranch(text) }, all] },
    ];
  });
  const rows = $derived(parts.flatMap((p) => p.rows));
  const isOff = (row: Row) => why !== null && row.switches === true && !row.current;

  // The first that is not the current one: Enter goes back to the branch before.
  $effect(() => {
    void query;
    active = Math.max(0, rows.findIndex((r) => !r.current));
  });

  async function move(to: number) {
    active = (to + rows.length) % rows.length;
    await tick();
    box?.querySelector(`#${CSS.escape(`${id}-${active}`)}`)?.scrollIntoView?.({ block: "nearest" });
  }

  function choose(row: Row | undefined) {
    if (row && !isOff(row)) row.run();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === "ArrowDown") void move(active + 1);
    else if (e.key === "ArrowUp") void move(active - 1);
    else if (e.key === "Enter") choose(rows[active]);
    else if (e.key === "Escape") onclose(true);
    else if (e.key === "Tab") onclose(true);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  onMount(() => {
    input?.focus();
    void branches.refresh().then(() => branches.loadRecent());
    const outside = (e: Event) => {
      const target = e.target as Node;
      if (!box?.contains(target) && !anchor.contains(target)) onclose(false);
    };
    addEventListener("pointerdown", outside, true);
    return () => removeEventListener("pointerdown", outside, true);
  });
</script>

<svelte:window onresize={() => onclose(false)} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div bind:this={box} class="ctx list" style:left="{place.left}px" style:top="{place.bottom + 4}px" {onkeydown}>
  <input
    bind:this={input}
    bind:value={query}
    role="combobox"
    aria-expanded="true"
    aria-controls={`${id}-list`}
    aria-activedescendant={rows.length > 0 ? `${id}-${active}` : undefined}
    aria-label="Find a branch"
    placeholder="Find a branch"
    dir="auto"
    autocomplete="off"
    spellcheck="false"
  />
  {#if why}<div class="ctx-title why" role="status">{why}</div>{/if}
  <div class="rows" role="listbox" id={`${id}-list`} aria-label="Branches">
    {#each parts as part, p (p)}
      {#if part.title && (part.rows.length > 0 || query.trim())}<div class="ctx-title" dir="auto">{part.title}</div>{/if}
      {#if !part.title}<div class="ctx-sep"></div>{/if}
      {#each part.rows as row (row.label)}
        {@const index = rows.indexOf(row)}
        <!-- The keys are those of the field, which keeps the focus. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <div
          class={["ctx-item", index === active && "active"]}
          id={`${id}-${index}`}
          role="option"
          tabindex="-1"
          aria-selected={index === active}
          aria-disabled={isOff(row) || undefined}
          onpointerdown={(e) => e.preventDefault()}
          onclick={() => choose(row)}
        >
          <bdi class={["ctx-label", row.name && "mono"]}>{row.label}</bdi>
          {#if row.note}<bdi class="note">{row.note}</bdi>{/if}
        </div>
      {/each}
    {/each}
  </div>
</div>

<style>
  .list {
    display: flex;
    flex-direction: column;
    width: 340px;
    max-height: min(520px, calc(100vh - 72px));
    overflow: hidden;
  }
  input {
    flex: none;
    margin: 4px;
    padding: 7px 9px;
    background: var(--bg-0);
    border: 1px solid var(--line-2);
    border-radius: var(--r-xs);
    color: var(--fg-0);
  }
  .rows {
    min-height: 0;
    overflow-y: auto;
  }
  .active:not([aria-disabled="true"]) {
    background: var(--volt-soft);
    color: var(--fg-0);
  }
  .why {
    white-space: normal;
  }
  .note {
    flex: none;
    max-width: 40%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--fg-2);
    font-size: var(--fs-xs);
  }
</style>
