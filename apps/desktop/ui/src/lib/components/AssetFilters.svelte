<script lang="ts">
  import { ASSET_KINDS } from "../asset-kinds";
  import { assets } from "../stores/assets.svelte";
  import Icon from "./Icon.svelte";

  const count = new Intl.NumberFormat("en-US");
  const facets = $derived(assets.head?.facets ?? null);
  const picked = $derived(assets.filters.kind);
  const kinds = $derived(ASSET_KINDS.filter(([kind]) => facets?.kinds[kind] || picked === kind));
  const allKinds = $derived(Object.values(facets?.kinds ?? {}).reduce((sum, n) => sum + n, 0));
  const folder = $derived(assets.head?.folder ?? "");
  const above = $derived(folder.split("/").slice(0, -1).join("/"));
</script>

<aside class="filters" aria-label="Filters">
  <section aria-labelledby="asset-kinds">
    <h2 id="asset-kinds" class="label">Kind</h2>
    <ul>
      <li>
        <button type="button" class="option" aria-pressed={picked === null} onclick={() => assets.filter({ kind: null })}>
          <Icon name="assets" size={14} />
          <span class="text">All kinds</span>
          <span class="count">{count.format(allKinds)}</span>
        </button>
      </li>
      {#each kinds as [kind, , many] (kind)}
        <li>
          <button
            type="button"
            class="option"
            data-kind={kind}
            aria-pressed={picked === kind}
            onclick={() => assets.filter({ kind: picked === kind ? null : kind })}
          >
            <Icon name="kind-{kind}" size={14} />
            <span class="text">{many}</span>
            <span class="count">{count.format(facets?.kinds[kind] ?? 0)}</span>
          </button>
        </li>
      {/each}
    </ul>
  </section>

  <section aria-labelledby="asset-folders">
    <h2 id="asset-folders" class="label">Folder</h2>
    {#if folder}
      <p class="current" title={folder}><bdi class="mono" dir="ltr">{folder}/</bdi></p>
      <button
        type="button"
        class="option"
        aria-label="Up to {above || 'all folders'}"
        onclick={() => assets.filter({ folder: above })}
      >
        <span class="up"><Icon name="chevron" size={14} /></span>
        <span class="text">{above ? above.split("/").at(-1) : "All folders"}</span>
      </button>
    {/if}
    <ul>
      {#each facets?.folders ?? [] as f (f.name)}
        <li>
          <button
            type="button"
            class="option"
            data-folder={f.name}
            title={f.name}
            onclick={() => assets.filter({ folder: folder ? `${folder}/${f.name}` : f.name })}
          >
            <Icon name="folder" size={14} />
            <bdi class="text" dir="ltr">{f.name}</bdi>
            <span class="count">{count.format(f.count)}</span>
          </button>
        </li>
      {/each}
    </ul>
    {#if facets && facets.folderTotal > facets.folders.length}
      <p class="more">{count.format(facets.folderTotal - facets.folders.length)} more folders. Search to narrow them.</p>
    {/if}
  </section>
</aside>

<style>
  .filters {
    width: 212px;
    flex: none;
    overflow-y: auto;
    padding: 14px 10px;
    border-right: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    gap: 18px;
  }
  h2 {
    margin: 0 0 6px;
    padding: 0 8px;
    font-weight: 700;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .option {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: var(--h-row);
    padding: 0 8px;
    border: 0;
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--fg-1);
    font-size: var(--fs-sm);
    text-align: start;
  }
  .option :global(svg) {
    flex: none;
    color: var(--fg-2);
  }
  .option:hover {
    background: var(--hover-soft);
  }
  .option:focus-visible {
    outline-offset: -2px;
  }
  .option[aria-pressed="true"] {
    background: var(--bg-4);
    color: var(--fg-0);
    font-weight: 600;
  }
  .option[aria-pressed="true"] :global(svg) {
    color: var(--fg-0);
  }
  .text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .count {
    color: var(--fg-2);
    font-size: var(--fs-xs);
    font-variant-numeric: tabular-nums;
  }
  .option[aria-pressed="true"] .count {
    color: var(--fg-1);
  }
  .up {
    display: grid;
    transform: rotate(180deg);
  }
  .current,
  .more {
    margin: 0;
    padding: 0 8px 6px;
    color: var(--fg-1);
    font-size: var(--fs-xs);
    overflow-wrap: anywhere;
  }
  .more {
    padding-top: 6px;
    color: var(--fg-2);
  }
</style>
