import type { AssetKind } from "./types";

/** Every kind in the order the filter lists them: [kind, one, many]. */
export const ASSET_KINDS: readonly (readonly [AssetKind, string, string])[] = [
  ["level", "Level", "Levels"],
  ["levelActor", "Level actor", "Level actors"],
  ["blueprint", "Blueprint", "Blueprints"],
  ["widget", "Widget", "Widgets"],
  ["material", "Material", "Materials"],
  ["texture", "Texture", "Textures"],
  ["mesh", "Mesh", "Meshes"],
  ["animation", "Animation", "Animations"],
  ["effect", "Effect", "Effects"],
  ["sound", "Sound", "Sounds"],
  ["data", "Data", "Data"],
  ["asset", "Other asset", "Other assets"],
  ["file", "Other file", "Other files"],
];

const ONE = new Map(ASSET_KINDS.map(([kind, one]) => [kind, one]));

export const kindLabel = (kind: AssetKind): string => ONE.get(kind) ?? kind;

/** What a repository of Unreal assets puts in `.gitattributes` to protect them. */
export const UNREAL_ATTRIBUTES = [
  "*.uasset filter=lfs diff=lfs merge=lfs -text lockable",
  "*.umap filter=lfs diff=lfs merge=lfs -text lockable",
].join("\n");
