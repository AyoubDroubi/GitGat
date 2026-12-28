/** What people type, as a name that Git takes: `feature/hero door` → `feature/hero-door`. */
export function branchNameOf(typed: string): string {
  return typed
    .trim()
    .replace(/[\s~^:?*[\]\\]+/g, "-")
    .replace(/@\{/g, "-")
    .replace(/\.{2,}/g, ".")
    .replace(/\/{2,}/g, "/")
    .split("/")
    .map((part) => part.replace(/^[.-]+/, "").replace(/(\.lock|\.)+$/i, ""))
    .filter((part) => part !== "")
    .join("/");
}
