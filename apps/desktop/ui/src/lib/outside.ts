import * as api from "./api";
import type { MenuEntry } from "./menu";
import { repo } from "./stores/repo.svelte";

/**
 * The kinds of files that Gate opens: text and pictures, never a program. The
 * backend decides (`api/outside.rs`, whose test compares the two lists); here
 * it only keeps an entry that can never work out of the menu.
 */
const OPENED = new Set(
  `
  bmp c cc cfg conf cpp cs css csv cxx dds diff exr gif glsl go h hdr hlsl hpp hxx ico ini inl java
  jpeg jpg json jsonc jsonl kt less log lua markdown md patch png properties proto psd rs scss sql
  svelte swift tga tif tiff toml tsv txt usf ush vue webp yaml yml
  `
    .trim()
    .split(/\s+/),
);

/** Text without a kind that says so. */
const OPENED_NAMES = new Set(`.editorconfig .gitattributes .gitignore codeowners license`.split(" "));

function isOpened(path: string): boolean {
  const name = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  return OPENED_NAMES.has(name) || OPENED.has(/\.([^.]+)$/.exec(name)?.[1] ?? "");
}

/** Runs what leaves Gate, and says why when it could not. */
async function leave(call: () => Promise<unknown>): Promise<void> {
  const here = repo.here();
  try {
    await call();
  } catch (e) {
    here.failed(e);
  }
}

export const openFile = (path: string) => leave(() => api.openFile(path));
/** Without a path: the repository itself. */
export const showInExplorer = (path: string | null = null) => leave(() => api.showInExplorer(path));
export const openTerminal = () => leave(() => api.openTerminal());

export const openItem = (path: string): MenuEntry =>
  isOpened(path) && { label: "Open", run: () => void openFile(path) };
export const explorerItem = (path: string | null = null): MenuEntry => ({
  label: "Show in Explorer",
  run: () => void showInExplorer(path),
});
