<script module lang="ts">
  import type { AssetKind } from "../types";

  export type IconName =
    | "changes"
    | "history"
    | "branches"
    | "assets"
    | "pulls"
    | "lock"
    | "search"
    | "chevron"
    | "shield"
    | "branch"
    | "logo"
    | "lock-open"
    | "folder"
    | "alert"
    | "close"
    | "file"
    | "caret-down"
    | "copy"
    | "check"
    | "settings"
    | "clock"
    | `kind-${AssetKind}`;
</script>

<script lang="ts">
  let { name, size = 16 }: { name: IconName; size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 16 16"
  fill="none"
  stroke="currentColor"
  stroke-width="1.5"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  focusable="false"
>
  {#if name === "changes"}
    <path d="M3 2.5h6.5L13 6v7.5H3z" />
    <path d="M9.5 2.5V6H13" />
    <path d="M5.5 10h5M8 7.5v5" />
  {:else if name === "history"}
    <circle cx="8" cy="8" r="5.5" />
    <path d="M8 4.8V8l2.2 1.4" />
  {:else if name === "branches"}
    <circle cx="4.5" cy="3.5" r="1.5" />
    <circle cx="4.5" cy="12.5" r="1.5" />
    <circle cx="11.5" cy="6" r="1.5" />
    <path d="M4.5 5v6M11.5 7.5c0 2-2.5 2.5-7 3.2" />
  {:else if name === "assets"}
    <path d="M8 1.8 13.5 5v6L8 14.2 2.5 11V5z" />
    <path d="M2.5 5 8 8.2 13.5 5M8 8.2v6" />
  {:else if name === "pulls"}
    <circle cx="4.5" cy="3.5" r="1.5" />
    <circle cx="4.5" cy="12.5" r="1.5" />
    <circle cx="11.5" cy="12.5" r="1.5" />
    <path d="M4.5 5v6M11.5 11V6.5a2 2 0 0 0-2-2H8M9.5 2.5 8 4.5l1.5 2" />
  {:else if name === "lock"}
    <rect x="3.5" y="7" width="9" height="6" rx="1.5" />
    <path d="M5.5 7V5.5a2.5 2.5 0 0 1 5 0V7" />
    <path d="M8 9.5v1.5" />
  {:else if name === "search"}
    <circle cx="7" cy="7" r="4.5" />
    <path d="m10.5 10.5 3 3" />
  {:else if name === "chevron"}
    <path d="m6 3.5 4.5 4.5L6 12.5" />
  {:else if name === "shield"}
    <path d="M8 1.8 13 3.6v4c0 3-2.1 5.2-5 6.6-2.9-1.4-5-3.6-5-6.6v-4z" />
    <path d="m5.8 8 1.6 1.6 2.8-3" />
  {:else if name === "branch"}
    <circle cx="5" cy="3.5" r="1.5" />
    <circle cx="5" cy="12.5" r="1.5" />
    <circle cx="11" cy="6" r="1.5" />
    <path d="M5 5v6M11 7.5c0 2.2-3 2.6-6 3.4" />
  {:else if name === "logo"}
    <circle cx="5.5" cy="3.5" r="1.5" />
    <circle cx="5.5" cy="12.5" r="1.5" />
    <circle cx="11" cy="6.5" r="1.5" />
    <path d="M5.5 5v6M11 8c0 2.2-3 2.6-5.5 3.2" />
  {:else if name === "lock-open"}
    <rect x="3.5" y="7" width="9" height="6" rx="1.5" />
    <path d="M5.5 7V5.5a2.5 2.5 0 0 1 5 0" />
  {:else if name === "folder"}
    <path d="M2 4.5a1 1 0 0 1 1-1h3.2l1.5 1.5H13a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z" />
  {:else if name === "alert"}
    <path d="M8 2.2 14.2 13H1.8z" />
    <path d="M8 6.5v3M8 11.3v.2" />
  {:else if name === "close"}
    <path d="m4 4 8 8M12 4l-8 8" />
  {:else if name === "file"}
    <path d="M4 1.8h5.2L12.5 5v9.2H4z" />
    <path d="M9 1.8V5h3.5" />
  {:else if name === "caret-down"}
    <path d="m4.5 6.5 3.5 3.5 3.5-3.5" />
  {:else if name === "copy"}
    <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
    <path d="M10.5 3.5v-.5a1 1 0 0 0-1-1H3.5a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h.5" />
  {:else if name === "check"}
    <path d="m3.5 8.5 3 3 6-7" />
  {:else if name === "clock"}
    <circle cx="8" cy="8" r="6" />
    <path d="M8 4.8V8l2.2 1.6" />
  {:else if name === "kind-level"}
    <path d="M1.8 12.5 6 5l3 5 1.8-2.6 3.4 5.1z" />
    <circle cx="11.5" cy="4" r="1.3" />
  {:else if name === "kind-levelActor"}
    <path d="M8 14.2s4.5-4 4.5-7.7a4.5 4.5 0 0 0-9 0c0 3.7 4.5 7.7 4.5 7.7z" />
    <circle cx="8" cy="6.5" r="1.5" />
  {:else if name === "kind-blueprint"}
    <rect x="1.8" y="3" width="4.7" height="4" rx="1" />
    <rect x="9.5" y="9" width="4.7" height="4" rx="1" />
    <path d="M6.5 5H8v6h1.5" />
  {:else if name === "kind-widget"}
    <rect x="2" y="3" width="12" height="10" rx="1.5" />
    <path d="M2 6h12M4.8 9.5h3.5" />
  {:else if name === "kind-material"}
    <circle cx="8" cy="8" r="5.8" />
    <path d="M5 7.5A3.2 3.2 0 0 1 7.5 5" />
  {:else if name === "kind-texture"}
    <rect x="2.5" y="2.5" width="11" height="11" rx="1.5" />
    <path d="M2.5 8h11M8 2.5v11" />
  {:else if name === "kind-mesh"}
    <path d="M8 2 14 13H2z" />
    <path d="M5 7.5h6L8 13z" />
  {:else if name === "kind-animation"}
    <circle cx="10.5" cy="8" r="3.7" />
    <path d="M1.8 5.5h3.5M1.8 8h2.7M1.8 10.5h3.5" />
  {:else if name === "kind-effect"}
    <path d="M7 2.5 8.3 6.7 12.5 8 8.3 9.3 7 13.5 5.7 9.3 1.5 8l4.2-1.3z" />
    <path d="M13 2v2.5M11.8 3.2h2.5" />
  {:else if name === "kind-sound"}
    <path d="M2 6.2v3.6h2.5L8 12.8V3.2L4.5 6.2z" />
    <path d="M10.5 6a3 3 0 0 1 0 4M12.5 4.2a5.5 5.5 0 0 1 0 7.6" />
  {:else if name === "kind-data"}
    <rect x="2" y="3" width="12" height="10" rx="1.5" />
    <path d="M2 6.5h12M2 9.7h12M6.5 6.5V13" />
  {:else if name === "kind-asset"}
    <path d="M8 1.8 13.5 5v6L8 14.2 2.5 11V5z" />
    <circle cx="8" cy="8" r="1.5" />
  {:else if name === "kind-file"}
    <path d="M4 1.8h5.2L12.5 5v9.2H4z" />
    <path d="M9 1.8V5h3.5" />
  {:else if name === "settings"}
    <circle cx="8" cy="8" r="2" />
    <path d="M8 1.8v1.7M8 12.5v1.7M1.8 8h1.7M12.5 8h1.7M3.6 3.6l1.2 1.2M11.2 11.2l1.2 1.2M3.6 12.4l1.2-1.2M11.2 4.8l1.2-1.2" />
  {/if}
</svg>
