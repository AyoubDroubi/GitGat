//! What a protected file is, for its icon, label and filter.
//!
//! Display only: nothing here decides whether a file is lockable. That comes
//! from `.gitattributes` on the default branch (`barrage_lfs`).

use serde::Serialize;

use crate::path::RepoPath;

/// The kind of an asset, guessed from its path alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AssetKind {
    Level,
    LevelActor,
    Blueprint,
    Widget,
    Material,
    Texture,
    Mesh,
    Animation,
    Effect,
    Sound,
    Data,
    /// Any other `.uasset`.
    Asset,
    /// Anything else that is protected.
    File,
}

impl AssetKind {
    pub const ALL: [AssetKind; 13] = [
        Self::Level,
        Self::LevelActor,
        Self::Blueprint,
        Self::Widget,
        Self::Material,
        Self::Texture,
        Self::Mesh,
        Self::Animation,
        Self::Effect,
        Self::Sound,
        Self::Data,
        Self::Asset,
        Self::File,
    ];

    /// Stable identifier, the same text the kind serialises to.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Level => "level",
            Self::LevelActor => "levelActor",
            Self::Blueprint => "blueprint",
            Self::Widget => "widget",
            Self::Material => "material",
            Self::Texture => "texture",
            Self::Mesh => "mesh",
            Self::Animation => "animation",
            Self::Effect => "effect",
            Self::Sound => "sound",
            Self::Data => "data",
            Self::Asset => "asset",
            Self::File => "file",
        }
    }
}

/// Folders Unreal keeps one-file-per-actor packages in.
const ACTOR_FOLDERS: [&str; 2] = ["__ExternalActors__", "__ExternalObjects__"];

/// File name and lower-cased extension (empty when there is none).
fn name_and_extension(path: &str) -> (&str, String) {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    (name, extension)
}

/// Index of the actor folder among the directory segments, if any.
fn actor_folder(segments: &[&str]) -> Option<usize> {
    let directories = segments.len().saturating_sub(1);
    segments[..directories]
        .iter()
        .position(|s| ACTOR_FOLDERS.iter().any(|f| s.eq_ignore_ascii_case(f)))
}

/// Kind of the file at `path`. Extensions and the actor folders match in any
/// case; Unreal's name prefixes match with case, so `a_file.uasset` is not an
/// animation.
pub fn asset_kind(path: &RepoPath) -> AssetKind {
    let (name, extension) = name_and_extension(path.as_str());
    match extension.as_str() {
        "umap" => AssetKind::Level,
        "png" | "tga" | "jpg" | "jpeg" | "exr" | "hdr" | "psd" => AssetKind::Texture,
        "fbx" | "obj" | "blend" => AssetKind::Mesh,
        "wav" | "ogg" | "mp3" => AssetKind::Sound,
        "uasset" => {
            let segments: Vec<&str> = path.as_str().split('/').collect();
            if actor_folder(&segments).is_some() {
                AssetKind::LevelActor
            } else {
                uasset_kind(name)
            }
        }
        _ => AssetKind::File,
    }
}

/// The prefix is everything before the first `_`, so no prefix can shadow a
/// longer one (`S_` and `SM_`).
fn uasset_kind(name: &str) -> AssetKind {
    let Some((prefix, _)) = name.split_once('_') else {
        return AssetKind::Asset;
    };
    match prefix {
        "BP" | "ABP" | "BPI" | "BPC" | "GA" | "GE" => AssetKind::Blueprint,
        "WBP" | "UI" => AssetKind::Widget,
        "M" | "MI" | "MF" | "MPC" => AssetKind::Material,
        "T" => AssetKind::Texture,
        "SM" | "SK" | "SKM" => AssetKind::Mesh,
        "A" | "AM" | "AS" | "BS" => AssetKind::Animation,
        "NS" | "NE" | "FX" => AssetKind::Effect,
        "S" | "SC" | "SFX" | "MS" => AssetKind::Sound,
        "DA" | "DT" | "E" | "F" => AssetKind::Data,
        _ => AssetKind::Asset,
    }
}

/// The level a level actor belongs to, e.g. `Content/Maps/Town.umap` for
/// `Content/__ExternalActors__/Maps/Town/A/BC/<name>.uasset`.
///
/// Unreal mirrors the level's own path below the actor folder and then adds
/// two hash folders of one and two characters. `None` when `path` is not a
/// level actor or does not have that shape. The level file is not checked for
/// existence.
pub fn level_of_actor(path: &RepoPath) -> Option<String> {
    if asset_kind(path) != AssetKind::LevelActor {
        return None;
    }
    let segments: Vec<&str> = path.as_str().split('/').collect();
    let folder = actor_folder(&segments)?;
    let [level @ .., first, second, _name] = &segments[folder + 1..] else {
        return None;
    };
    if level.is_empty() || first.chars().count() != 1 || second.chars().count() != 2 {
        return None;
    }
    let mut parts = segments[..folder].to_vec();
    parts.extend_from_slice(level);
    Some(format!("{}.umap", parts.join("/")))
}

/// The level that `path` is a part of: the level file itself, its baked
/// lighting (`Town_BuiltData.uasset`) or one of its actors.
pub fn level_of(path: &RepoPath) -> Option<String> {
    if asset_kind(path) == AssetKind::Level {
        return Some(path.as_str().to_owned());
    }
    path.as_str()
        .strip_suffix("_BuiltData.uasset")
        .map(|level| format!("{level}.umap"))
        .or_else(|| level_of_actor(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_its_lighting_and_its_actors_belong_together() {
        let level = Some("Content/Maps/Town.umap".to_owned());
        for part in [
            "Content/Maps/Town.umap",
            "Content/Maps/Town_BuiltData.uasset",
            "Content/__ExternalActors__/Maps/Town/A/BC/XYZ.uasset",
        ] {
            assert_eq!(level_of(&path(part)), level, "{part}");
        }
        assert_eq!(level_of(&path("Content/BP_Door.uasset")), None);
    }

    fn path(s: &str) -> RepoPath {
        RepoPath::parse(s).unwrap()
    }

    #[test]
    fn kinds_follow_the_table() {
        use AssetKind::*;
        let table: &[(AssetKind, &[&str])] = &[
            (Level, &["Content/Maps/Town.umap", "BP_Odd.UMAP"]),
            (
                LevelActor,
                &[
                    "Content/__ExternalActors__/Maps/Town/A/BC/XYZ.uasset",
                    "Content/__ExternalObjects__/Maps/Town/A/BC/XYZ.uasset",
                    // The folder wins over the name prefix.
                    "Content/__ExternalActors__/BP_Thing.uasset",
                ],
            ),
            (
                Blueprint,
                &[
                    "BP_Hero.uasset",
                    "ABP_Hero.uasset",
                    "BPI_Use.uasset",
                    "BPC_Health.uasset",
                    "GA_Jump.uasset",
                    "GE_Burn.uasset",
                    "Content/BP_Hero.UASSET",
                ],
            ),
            (Widget, &["WBP_Menu.uasset", "UI_Icon.uasset"]),
            (
                Material,
                &[
                    "M_Rock.uasset",
                    "MI_Rock.uasset",
                    "MF_Blend.uasset",
                    "MPC_Wind.uasset",
                ],
            ),
            (
                Texture,
                &[
                    "T_Rock.uasset",
                    "a.png",
                    "a.tga",
                    "a.jpg",
                    "a.jpeg",
                    "a.exr",
                    "a.hdr",
                    "a.PSD",
                    "BP_shot.png",
                ],
            ),
            (
                Mesh,
                &[
                    "SM_Rock.uasset",
                    "SK_Hero.uasset",
                    "SKM_Hero.uasset",
                    "a.fbx",
                    "a.obj",
                    "a.blend",
                ],
            ),
            (
                Animation,
                &[
                    "A_Run.uasset",
                    "AM_Hit.uasset",
                    "AS_Idle.uasset",
                    "BS_Walk.uasset",
                ],
            ),
            (
                Effect,
                &["NS_Fire.uasset", "NE_Spark.uasset", "FX_Smoke.uasset"],
            ),
            (
                Sound,
                &[
                    "S_Step.uasset",
                    "SC_Step.uasset",
                    "SFX_Hit.uasset",
                    "MS_Wind.uasset",
                    "a.wav",
                    "a.ogg",
                    "a.mp3",
                ],
            ),
            (
                Data,
                &[
                    "DA_Item.uasset",
                    "DT_Items.uasset",
                    "E_State.uasset",
                    "F_Row.uasset",
                ],
            ),
            (
                Asset,
                &[
                    "Hero.uasset",
                    "a_file.uasset",
                    "bp_hero.uasset",
                    "BPHero.uasset",
                    "XX_Hero.uasset",
                    "_BP_Hero.uasset",
                    "BP_Folder/Hero.uasset",
                    "مستوى 1/بطل.uasset",
                ],
            ),
            (
                File,
                &["T_notes.txt", "Makefile", "a.uasset.bak", "umap", ".umapx"],
            ),
        ];
        for (kind, names) in table {
            for name in *names {
                assert_eq!(asset_kind(&path(name)), *kind, "{name}");
            }
        }
        // Every kind has a row, and its identifier is what it serialises to.
        for kind in AssetKind::ALL {
            assert!(table.iter().any(|(k, _)| *k == kind), "{kind:?}");
        }
    }

    #[test]
    fn an_actor_names_its_level() {
        let table = [
            (
                "Content/__ExternalActors__/Maps/Town/A/BC/XYZ.uasset",
                Some("Content/Maps/Town.umap"),
            ),
            (
                "Content/__ExternalObjects__/Town/0/9Z/XYZ.uasset",
                Some("Content/Town.umap"),
            ),
            (
                "Plugins/P/Content/__externalactors__/مستوى 1/A/BC/X.uasset",
                Some("Plugins/P/Content/مستوى 1.umap"),
            ),
            ("__ExternalActors__/Town/A/BC/X.uasset", Some("Town.umap")),
            // No level part, or not the hash folders Unreal writes.
            ("Content/__ExternalActors__/A/BC/X.uasset", None),
            ("Content/__ExternalActors__/X.uasset", None),
            ("Content/__ExternalActors__/Maps/Town/X.uasset", None),
            ("Content/Maps/Town.umap", None),
            ("Content/BP_Hero.uasset", None),
        ];
        for (actor, level) in table {
            assert_eq!(level_of_actor(&path(actor)).as_deref(), level, "{actor}");
        }
    }
}
