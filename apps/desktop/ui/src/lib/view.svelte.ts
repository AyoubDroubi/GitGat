import type { Route } from "./route.svelte";

/** localStorage key. It holds nothing about a repository. */
export const VIEW_KEY = "barrage-gate.view";

interface Kept {
  screen?: Route;
  diff?: "unified" | "split";
  files?: number;
  details?: number;
  folders?: boolean;
  checks?: boolean;
}

function read(): Record<string, unknown> {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(VIEW_KEY) ?? "{}");
    return typeof kept === "object" && kept !== null ? (kept as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

const width = (value: unknown) =>
  typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.round(value) : null;

/** How the person left the window. The screens and the panes open that way again. */
class ViewStore {
  private kept = $state<Kept>({});
  /** For both diffs, until the window closes: kept longer, it would hide changes from someone who forgot it. */
  ignoreSpaces = $state(false);

  constructor() {
    const kept = read();
    this.kept = {
      screen: typeof kept.screen === "string" ? (kept.screen as Route) : undefined,
      diff: kept.diff === "split" ? "split" : undefined,
      files: width(kept.files) ?? undefined,
      details: width(kept.details) ?? undefined,
      folders: kept.folders === true || undefined,
      checks: kept.checks === false ? false : undefined,
    };
  }

  private keep(change: Kept): void {
    this.kept = { ...this.kept, ...change };
    try {
      localStorage.setItem(VIEW_KEY, JSON.stringify(this.kept));
    } catch {
      // No storage: it holds until the window closes.
    }
  }

  /** As it was written: `route` checks that this screen exists. */
  get screen(): Route | undefined {
    return this.kept.screen;
  }
  set screen(screen: Route) {
    this.keep({ screen });
  }

  get diff(): "unified" | "split" {
    return this.kept.diff ?? "unified";
  }
  set diff(diff: "unified" | "split") {
    this.keep({ diff });
  }

  /** Width of the file list in Changes; `null`: what fits the window. */
  get files(): number | null {
    return this.kept.files ?? null;
  }
  set files(files: number | null) {
    this.keep({ files: files ?? undefined });
  }

  /** Changes groups its files by folder. */
  get folders(): boolean {
    return this.kept.folders === true;
  }
  set folders(folders: boolean) {
    this.keep({ folders: folders || undefined });
  }

  /** Gate asks the server for new commits by itself. */
  get checks(): boolean {
    return this.kept.checks !== false;
  }
  set checks(checks: boolean) {
    this.keep({ checks: checks ? undefined : false });
  }

  /** Width of the commit details in History; `null`: what fits the window. */
  get details(): number | null {
    return this.kept.details ?? null;
  }
  set details(details: number | null) {
    this.keep({ details: details ?? undefined });
  }

  reset(): void {
    this.ignoreSpaces = false;
    this.keep({ screen: undefined, diff: undefined, files: undefined, details: undefined, folders: undefined, checks: undefined });
  }
}

export const view = new ViewStore();
