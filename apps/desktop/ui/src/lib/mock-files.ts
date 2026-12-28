// The repository files of the fixture backend, and what `barrage-git`'s
// `standard.rs` and `ignore.rs` answer about them in the app.

import type { IgnoreKind, IgnoreReason, RepoFileId, RepoFileState, RepoFilesView, RulePreview, SuggestOptions } from "./types";

const NAMES: Record<RepoFileId, string> = {
  gitignore: ".gitignore",
  gitattributes: ".gitattributes",
  editorconfig: ".editorconfig",
  readme: "README.md",
  license: "LICENSE",
  contributing: "CONTRIBUTING.md",
  codeowners: "CODEOWNERS",
  gitmodules: ".gitmodules",
  lfsconfig: ".lfsconfig",
  mailmap: ".mailmap",
  blameIgnoreRevs: ".git-blame-ignore-revs",
};

/** The files of one made-up repository. */
export interface MockFiles {
  states: Partial<Record<RepoFileId, { state: RepoFileState; foundName: string }>>;
  texts: Partial<Record<RepoFileId, string>>;
  projects: string[];
  tracked: string[];
  untracked: string[];
}

export function gameFiles(): MockFiles {
  return {
    states: {
      gitattributes: { state: "found", foundName: ".gitattributes" },
      readme: { state: "found", foundName: "README.md" },
    },
    texts: {},
    projects: ["Game"],
    tracked: ["README.md", "Game/Saved/Config/Editor.ini", "Game/Saved/Logs/ShafaqGame.log"],
    untracked: ["Game/Saved/new.sav", "Game/Intermediate/Build/Rules.obj", "Game/ShafaqGame.sln"],
  };
}

export function toolsFiles(): MockFiles {
  return {
    states: {
      gitignore: { state: "utf16", foundName: ".gitignore" },
      gitattributes: { state: "wrongName", foundName: ".gitattributes.txt" },
      readme: { state: "found", foundName: "README.md" },
    },
    texts: {},
    projects: [],
    tracked: ["README.md"],
    untracked: [],
  };
}

/** Enough of git's patterns for the rules that the fixture suggests. */
function matches(rule: string, path: string): boolean {
  const anchored = rule.startsWith("/");
  const folder = rule.endsWith("/");
  const body = rule.slice(anchored ? 1 : 0, folder ? -1 : undefined);
  const glob = body
    .split("/")
    .map((p) => (p === "**" ? "\0" : p.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, "[^/]*").replace(/\?/g, "[^/]")))
    .join("/")
    .replaceAll("\0/", "(?:.*/)?");
  const start = anchored || body.includes("/") ? "^" : "(?:^|/)";
  return new RegExp(`${start}${glob}${folder ? "/" : "(?:/|$)"}`).test(path);
}

const rulesOf = (text: string) =>
  text.split(/\r?\n/).flatMap((pattern, i) => (pattern.trim() && !pattern.startsWith("#") ? [{ pattern, line: i + 1 }] : []));

const met = (text: string, paths: string[]) => paths.filter((p) => rulesOf(text).some((r) => matches(r.pattern, p)));

export function viewOf(f: MockFiles): RepoFilesView {
  const own = rulesOf(f.texts.gitignore ?? "").map((r) => r.pattern);
  const lacking =
    f.states.gitignore?.state === "found"
      ? rulesOf(suggest(f, "gitignore", { kind: kindOf(f), pluginPrograms: false, bakedLighting: false }))
          .map((r) => r.pattern)
          .filter((p) => !own.includes(p))
      : [];
  return {
    files: (Object.keys(NAMES) as RepoFileId[]).map((id) => ({
      id,
      name: NAMES[id],
      state: f.states[id]?.state ?? "missing",
      foundName: f.states[id]?.foundName ?? null,
    })),
    projects: f.projects,
    trackedIgnored: met(f.texts.gitignore ?? "", f.tracked),
    kind: kindOf(f),
    missingRules: lacking.filter((p) => !own.includes(`!${p}`)),
    ownRules: [],
    leftOutRules: lacking.filter((p) => own.includes(`!${p}`)).map((rule) => ({ rule, keeps: `!${rule}` })),
  };
}

const kindOf = (f: MockFiles): IgnoreKind => (f.projects.length > 0 ? "unreal" : "empty");

export function licenceOf(id: string, year: number, holder: string): string {
  return id === "mit" ? `MIT License\n\nCopyright (c) ${year} ${holder}\n` : `The text of ${id}\n`;
}

export function suggest(f: MockFiles, id: RepoFileId, options: SuggestOptions): string {
  if (id !== "gitignore") return `# ${NAMES[id]}\n`;
  if (options.kind === "empty") return "# One rule on each line\n";
  if (options.kind === "rust") return "# Cargo makes this again by itself\ntarget/\n";
  if (options.kind !== "unreal") return `# ${options.kind}\nbin/\n`;
  const lines = f.projects.flatMap((p) => {
    const base = p ? `/${p}/` : "/";
    return [
      "# Unreal makes these again by itself",
      ...["Saved/", "Intermediate/", "DerivedDataCache/", "Binaries/", "Plugins/**/Intermediate/", ".vs/", "*.sln"],
      ...(options.pluginPrograms ? ["Plugins/**/Binaries/"] : []),
      ...(options.bakedLighting ? ["Content/**/*_BuiltData.uasset"] : []),
    ].map((l) => (l.startsWith("#") ? l : base + l));
  });
  return `${lines.join("\n")}\n`;
}

export function previewOf(f: MockFiles, text: string): RulePreview {
  const first = (paths: string[]) => ({ total: paths.length, paths: paths.slice(0, 100) });
  return { hidden: first(met(text, f.untracked)), tracked: first(met(text, f.tracked)) };
}

export function why(f: MockFiles, path: string): IgnoreReason {
  const rule = rulesOf(f.texts.gitignore ?? "").filter((r) => matches(r.pattern, path)).at(-1);
  return {
    rule: rule ? { source: ".gitignore", ...rule, ignores: true } : null,
    tracked: f.tracked.includes(path),
  };
}
