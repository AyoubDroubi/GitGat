<script module lang="ts">
  /** Names of files that the window can draw. */
  export const isPicture = (path: string) => /\.(png|jpe?g|gif|webp|bmp)$/i.test(path);

  export type PictureMode = "side" | "over";
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import * as api from "../api";
  import { formatBytes } from "../format";
  import { friendly } from "../messages";
  import { repo } from "../stores/repo.svelte";
  import { sync } from "../stores/sync.svelte";
  import { toasts } from "../stores/toast.svelte";
  import type { PictureAt, PictureView } from "../types";

  let {
    before,
    now,
    of,
    mode,
    onboth,
  }: {
    before: PictureAt;
    now: PictureAt;
    /** Another object asks for both again. */
    of: unknown;
    mode: PictureMode;
    /** Whether there are two pictures to lay one over the other. */
    onboth: (both: boolean) => void;
  } = $props();

  type Side = "before" | "now";
  const NAME: Record<Side, string> = { before: "Before", now: "Now" };

  let read = $state.raw<Record<Side, PictureView | "failed"> | null>(null);
  let sizes = $state<Partial<Record<Side, string>>>({});
  let loading = $state<Side | null>(null);
  let share = $state(50);
  /** Counts the reads: an answer to an earlier one is not shown. */
  let turn = 0;

  const at = $derived({ before, now });
  const key = $derived([before.at, before.path, now.at, now.path].join("\n"));
  const both = $derived(read !== null && [read.before, read.now].every((p) => p !== "failed" && p.state === "here"));

  $effect(() => onboth(both));

  $effect(() => {
    void key;
    // Another file: the old pictures go at once. The same one again: they stay until the new ones are here.
    untrack(() => {
      read = null;
      sizes = {};
      share = 50;
    });
  });

  $effect(() => {
    void key;
    void of;
    untrack(() => void load());
  });

  async function load() {
    const mine = ++turn;
    const one = (side: Side) => api.readPicture(at[side]).catch(() => "failed" as const);
    const [b, n] = await Promise.all([one("before"), one("now")]);
    if (mine === turn) read = { before: b, now: n };
  }

  async function download(side: Side) {
    if (loading || sync.waiting) return;
    const here = repo.here();
    loading = side;
    try {
      if (sync.isChecking) await sync.makeWay();
      await api.fetchPicture(at[side]);
      await load();
    } catch (e) {
      const err = api.toApiError(e);
      if (err.kind !== "cancelled") toasts.error({ ...friendly(err), message: here.say(friendly(err).message) });
    } finally {
      loading = null;
    }
  }

  const kindOf = (data: string) => /^data:image\/(\w+)/.exec(data)?.[1].toUpperCase() ?? "";

  function caption(side: Side): string {
    const p = read?.[side];
    if (!p || p === "failed" || p.state !== "here") return NAME[side];
    return [NAME[side], sizes[side], kindOf(p.data), formatBytes(p.size)].filter(Boolean).join(" · ");
  }

  function measure(side: Side, e: Event) {
    const { naturalWidth: w, naturalHeight: h } = e.currentTarget as HTMLImageElement;
    if (w > 0) sizes[side] = `${w} × ${h}`;
  }
</script>

{#snippet empty(side: Side, p: PictureView | "failed")}
  <div class="square none">
    {#if p === "failed"}
      <p>This version could not be read.</p>
      <button type="button" onclick={() => void load()}>Try again</button>
    {:else if p.state === "none"}
      <p>{side === "before" ? "The picture is new." : "The picture was deleted."}</p>
    {:else if p.state === "notHere"}
      <p>{side === "before" ? "The older version" : "This version"} isn’t on this computer.</p>
      <button type="button" disabled={loading !== null || sync.waiting !== null} title={sync.waiting ?? undefined} onclick={() => void download(side)}>
        {loading === side ? "Downloading…" : `Download (${formatBytes(p.size)})`}
      </button>
    {:else if p.state === "tooLarge"}
      <p>{formatBytes(p.size)}: too large to show here.</p>
    {:else}
      <p>Gate can’t draw this version ({formatBytes(p.state === "other" ? p.size : 0)}).</p>
    {/if}
  </div>
{/snippet}

<div class="scroll" tabindex="-1" data-focus-target>
  {#if !read}
    <p class="reading">Reading the pictures…</p>
  {:else if mode === "over" && both && read.before !== "failed" && read.before.state === "here" && read.now !== "failed" && read.now.state === "here"}
    <div class="pics one">
      <figure>
        <div class="square">
          <img src={read.before.data} alt="Before" onload={(e) => measure("before", e)} />
          <img src={read.now.data} alt="Now" style:opacity={share / 100} onload={(e) => measure("now", e)} />
        </div>
        <figcaption>{caption("before")}<br />{caption("now")}</figcaption>
      </figure>
      <label class="slide">
        <span>Before</span><input type="range" min="0" max="100" bind:value={share} aria-label="From before to now" /><span>Now</span>
      </label>
    </div>
  {:else}
    <div class="pics">
      {#each ["before", "now"] as const as side (side)}
        {@const p = read[side]}
        <figure>
          {#if p !== "failed" && p.state === "here"}
            <div class="square"><img src={p.data} alt={NAME[side]} onload={(e) => measure(side, e)} /></div>
          {:else}
            {@render empty(side, p)}
          {/if}
          <figcaption>{caption(side)}</figcaption>
        </figure>
      {/each}
    </div>
  {/if}
</div>

<style>
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
  .reading {
    margin: 20px;
    color: var(--fg-1);
  }
  .pics {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
    padding: 20px;
  }
  .pics.one {
    grid-template-columns: minmax(0, 480px);
    justify-content: center;
  }
  figure {
    min-width: 0;
    margin: 0;
  }
  figcaption {
    margin-top: 8px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    text-align: center;
  }
  /* The squares show where a picture is transparent. */
  .square {
    box-sizing: border-box;
    aspect-ratio: 1;
    display: grid;
    place-items: center;
    padding: 20px;
    overflow: hidden;
    border: 1px solid var(--line-2);
    border-radius: var(--r-md);
    background: repeating-conic-gradient(var(--bg-2) 0 25%, var(--bg-1) 0 50%) 0 0 / 20px 20px;
  }
  .square img {
    grid-area: 1 / 1;
    max-width: 100%;
    max-height: 100%;
    min-width: 0;
    min-height: 0;
    object-fit: contain;
  }
  .none {
    align-content: center;
    gap: 12px;
    background: var(--bg-1);
    color: var(--fg-1);
    text-align: center;
  }
  .none p {
    margin: 0;
  }
  .slide {
    display: flex;
    align-items: center;
    gap: 12px;
    color: var(--fg-1);
    font-size: var(--fs-sm);
  }
  .slide input {
    flex: 1;
    accent-color: var(--volt);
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
</style>
