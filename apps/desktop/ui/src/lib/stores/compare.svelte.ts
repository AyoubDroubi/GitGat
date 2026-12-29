import * as api from "../api";
import { formatBytes } from "../format";
import type { CompareCheck, CompareTarget } from "../types";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

export type CompareState =
  | { s: "checking" }
  | { s: "ready"; check: CompareCheck }
  | { s: "downloading"; bytes: number }
  | { s: "opening"; engine: string }
  /** Something is missing on this computer: checked again whenever the list is read again. */
  | { s: "blocked"; kind: string; text: string }
  /** Stays until the person tries again. */
  | { s: "failed"; text: string; canRetry: boolean };

const OFFLINE = "Couldn't download the previous version. Check your connection and try again.";

/** What stands in the way. The message of the backend is the version or the folder. */
const BLOCKED: Record<string, (message: string) => string> = {
  engine_not_found: (version) => `This project uses Unreal Engine ${version}, which wasn't found on this computer.`,
  custom_engine_not_found: () =>
    "This project uses a custom Unreal Engine build that wasn't found on this computer.",
  no_project: () => "No .uproject file was found above this file, so Unreal Editor can't open it.",
  engine_not_trusted: (folder) =>
    `This project points to an Unreal Engine that isn't registered on this computer: ${folder}`,
  diff_in_path: (folder) => `Unreal Editor can't compare files here, because this path contains “-diff”: ${folder}`,
  one_version: () => "There is only one version, so there is nothing to compare.",
  compare_running: () => "A comparison is already open for this project. Close it in Unreal Editor first.",
};

const FAILED: Record<string, string> = {
  lfs_download: OFFLINE,
  authentication_failed:
    "Couldn't download the previous version: the server refused the sign-in. Sign in to it, then try again.",
  remote_unavailable: OFFLINE,
  timeout: OFFLINE,
  lfs_not_on_server: "The previous version isn't on the Git LFS server.",
  lfs_missing: "Git LFS isn't installed, so the previous version can't be downloaded.",
  temp_write: "Couldn't write the temporary copies. Check the free space on this drive.",
};

function after(e: unknown): Extract<CompareState, { s: "blocked" | "failed" }> {
  const { kind, message } = api.toApiError(e);
  const blocked = BLOCKED[kind];
  if (blocked) return { s: "blocked", kind, text: blocked(message) };
  const text = kind === "editor_not_started" ? `Unreal Editor didn't start. ${message}` : (FAILED[kind] ?? message);
  return { s: "failed", text, canRetry: kind !== "lfs_not_on_server" };
}

/** "5.7.4" → "5.7" */
const short = (version: string) => version.split(".").slice(0, 2).join(".");

/** The comparison that the open diff offers. */
class CompareStore {
  state = $state.raw<CompareState>({ s: "checking" });

  private target: CompareTarget | null = null;
  private key = "";
  /** What the last check found; null while none went through. */
  private found: CompareCheck | null = null;
  /** Grows with everything that makes an answer on its way worthless. */
  private seq = 0;
  private preparing = false;

  constructor() {
    // The backend stops the preparing itself when another repository opens.
    repo.onOpen(() => {
      this.preparing = false;
      this.show(null);
    });
  }

  /** The same one again, as after each reading of the list, disturbs nothing. */
  show(target: CompareTarget | null): void {
    const key = target ? JSON.stringify([target.type, target.path, "id" in target ? target.id : ""]) : "";
    if (key === this.key) {
      if (target && (this.state.s === "ready" || this.state.s === "blocked")) void this.check();
      return;
    }
    this.stop();
    this.target = target;
    this.key = key;
    this.found = null;
    this.state = { s: "checking" };
    if (target) void this.check();
  }

  /** The text before stays until the answer is there. */
  private async check(): Promise<void> {
    const mine = ++this.seq;
    try {
      const found = await api.compareCheck(this.target!);
      if (mine !== this.seq) return;
      this.found = found;
      this.state = { s: "ready", check: found };
    } catch (e) {
      if (mine !== this.seq || api.isRefused(e)) return;
      this.found = null;
      this.state = after(e);
    }
  }

  retry(): void {
    if (this.found) void this.start();
    else void this.check();
  }

  async start(): Promise<void> {
    const { target, found } = this;
    if (!target || !found || this.preparing || this.state.s === "opening") return;
    const mine = ++this.seq;
    const engine = short(found.engine);
    this.preparing = true;
    let isOpening = false;
    this.state =
      found.download === null ? { s: "opening", engine } : { s: "downloading", bytes: found.download };
    try {
      const { id } = await api.comparePrepare(target);
      if (mine !== this.seq) return;
      this.preparing = false;
      this.state = { s: "opening", engine };
      isOpening = true;
      await api.compareOpen(id);
      toasts.info("Unreal Editor is starting.");
      if (mine === this.seq) this.state = { s: "blocked", kind: "compare_running", text: BLOCKED.compare_running("") };
    } catch (e) {
      if (api.isRefused(e)) return;
      if (mine !== this.seq) {
        // The person went on to another file and still waits for the editor.
        if (isOpening) toasts.error({ ...api.toApiError(e), message: after(e).text });
        return;
      }
      this.preparing = false;
      this.state = api.toApiError(e).kind === "cancelled" ? { s: "ready", check: found } : after(e);
    }
  }

  cancel(): void {
    this.stop();
    if (this.found) this.state = { s: "ready", check: this.found };
  }

  /** An editor of this repository was closed. */
  closed(): void {
    if (this.target && this.state.s === "blocked") void this.check();
  }

  private stop(): void {
    this.seq++;
    if (!this.preparing) return;
    this.preparing = false;
    api.cancelCompare().catch(() => {});
  }
}

export const compare = new CompareStore();

export function compareText(state: CompareState): string {
  switch (state.s) {
    case "checking":
    case "ready":
      return "Opens both versions in Unreal Editor; some asset types open as text. This runs the project’s own code, and what you save there changes its files.";
    case "downloading":
      return `Getting the previous version from Git LFS… ${formatBytes(state.bytes)}`;
    case "opening":
      return `Starting Unreal Editor ${state.engine}… This can take a while.`;
    default:
      return state.text;
  }
}
