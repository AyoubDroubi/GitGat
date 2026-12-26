/** Human-readable size, 1024-based, one decimal from KB up. */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value.toFixed(1)} ${units[unit]}`;
}

/** Splits a '/'-path into its folder (with trailing '/') and file name. */
export function splitPath(path: string): { folder: string; name: string } {
  const cut = path.lastIndexOf("/");
  if (cut < 0) return { folder: "", name: path };
  return { folder: path.slice(0, cut + 1), name: path.slice(cut + 1) };
}

/** Banner shown on Changes and Assets while lockability can't be resolved. */
export function lockabilityWarning(message: string): string {
  return `Protected-file rules unavailable: ${message}. Lockable files can't be detected; commits of binary assets are not protected.`;
}

/** "Commit 1 file to main", "Commit 2 files to feature/x". */
export function commitLabel(count: number, branch: string | null): string {
  const files = count === 1 ? "file" : "files";
  return `Commit ${count} ${files} to ${branch ?? "no branch"}`;
}

/** A commit id as people quote it. */
export const shortId = (id: string): string => id.slice(0, 7);

/** Short relative time for unix seconds. */
export function relativeTime(unixSeconds: number, nowSeconds = Date.now() / 1000): string {
  const d = Math.max(0, nowSeconds - unixSeconds);
  if (d < 60) return "just now";
  if (d < 3600) return `${Math.floor(d / 60)}m ago`;
  if (d < 86400) return `${Math.floor(d / 3600)}h ago`;
  if (d < 86400 * 30) return `${Math.floor(d / 86400)}d ago`;
  return new Date(unixSeconds * 1000).toLocaleDateString();
}

/** "dev.azure.com · shafaq" from a remote URL; null without one, or when it is a folder. */
export function remoteHost(remote: string | null): string | null {
  if (!remote) return null;
  // scp-like "git@host:org/repo". One letter before the colon is a drive.
  const scp = /^(?:[^@/\\]+@)?([^@:/\\]{2,}):(?!\/\/)\/?([^/]+)/.exec(remote);
  if (scp) return `${scp[1]} · ${scp[2]}`;
  try {
    const url = new URL(remote);
    if (!url.host) return null;
    const first = url.pathname.split("/").filter(Boolean)[0];
    return first ? `${url.host} · ${first}` : url.host;
  } catch {
    return null;
  }
}

/**
 * The folder that holds the repository at `root`, short enough for the sidebar:
 * the drive (or server) and the last folder, "D:\…\Games". The repository's
 * own name is shown above it.
 */
export function shortLocation(root: string): string {
  const sep = root.includes("\\") ? "\\" : "/";
  const [, start, rest] = /^([\\/]{2}[^\\/]+[\\/]|[a-z]:[\\/]|[\\/])?(.*)$/i.exec(root)!;
  const folders = rest.split(/[\\/]/).filter(Boolean).slice(0, -1);
  return (start ?? "") + (folders.length > 2 ? `…${sep}${folders.at(-1)}` : folders.join(sep));
}

/** "Dec 20, 2026 · 14:05", in the user's own time zone. */
export function exactTime(unixSeconds: number): string {
  const d = new Date(unixSeconds * 1000);
  const date = d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
  const time = d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", hour12: false });
  return `${date} · ${time}`;
}

/** History date column: "5m ago", "3h ago", "Yesterday", "Dec 20", "Dec 20, 2025". */
export function historyDate(unixSeconds: number, nowSeconds = Date.now() / 1000): string {
  const d = Math.max(0, nowSeconds - unixSeconds);
  if (d < 60) return "just now";
  if (d < 3600) return `${Math.floor(d / 60)}m ago`;
  const then = new Date(unixSeconds * 1000);
  const now = new Date(nowSeconds * 1000);
  const dayStart = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((dayStart(now) - dayStart(then)) / 86_400_000);
  if (days === 0) return `${Math.floor(d / 3600)}h ago`;
  if (days === 1) return "Yesterday";
  const sameYear = then.getFullYear() === now.getFullYear();
  return then.toLocaleDateString("en-US", { month: "short", day: "numeric", ...(sameYear ? {} : { year: "numeric" }) });
}
