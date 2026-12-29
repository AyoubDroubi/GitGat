import { formatBytes } from "./format";
import type { SyncProgress } from "./types";

const STEP: Record<SyncProgress["step"], string> = {
  preparing: "Preparing",
  receiving: "Receiving",
  receivingAssets: "Receiving large files",
  sending: "Sending",
  sendingAssets: "Sending large files",
  unpacking: "Unpacking",
  files: "Updating files",
};

/** `Receiving 45% · 12.0 MB`. Each step counts from 0 again, so it is named. */
export function howFar({ step, percent, bytes }: SyncProgress): string {
  const size = bytes === null || bytes === 0 ? "" : ` · ${formatBytes(bytes)}`;
  return percent === null ? `${STEP[step]}…` : `${STEP[step]} ${percent}%${size}`;
}

/** `Receiving large files: 412 of 1,390 files, 2.1 GB`, where there is a line for it. */
export function howMany({ step, done, total, bytes }: SyncProgress): string {
  const what = step === "receivingAssets" || step === "sendingAssets" || step === "files" ? "files" : "objects";
  const count = total === null ? done.toLocaleString("en") : `${done.toLocaleString("en")} of ${total.toLocaleString("en")}`;
  return `${STEP[step]}: ${count} ${what}${bytes ? `, ${formatBytes(bytes)}` : ""}`;
}
