//! The engines of this computer, and the one that a project asks for.
//!
//! A repository can name a folder. What lies there is started only if this
//! computer knows it as an engine too: from the launcher, from the registry, or
//! because the person added it. A name that leads to another computer is not
//! even looked at before that: Windows would offer the person's sign-in there.

use std::{
    cmp::Reverse,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{CompareError, EngineChoice, Project, project::read_json};

const EDITOR: &str = "Engine/Binaries/Win64/UnrealEditor.exe";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engine {
    /// Such as `5.7.4`.
    pub version: String,
    pub folder: PathBuf,
}

impl Engine {
    pub(crate) fn editor(&self) -> PathBuf {
        self.folder.join(EDITOR)
    }

    /// `fallback` stands for the version where the engine does not say it.
    fn at(folder: &Path, fallback: &str) -> Option<Self> {
        let folder = dunce::canonicalize(folder).ok()?;
        if !folder.join(EDITOR).is_file() {
            return None;
        }
        let about = read_json(&folder.join("Engine/Build/Build.version"));
        let part = |name: &str| about.as_ref()?.get(name)?.as_u64();
        let version = match (part("MajorVersion"), part("MinorVersion")) {
            (Some(major), Some(minor)) => {
                format!("{major}.{minor}.{}", part("PatchVersion").unwrap_or(0))
            }
            _ => fallback.to_owned(),
        };
        Some(Self { version, folder })
    }

    fn numbers(&self) -> Vec<u64> {
        let parts = self.version.split('.');
        parts.map(|part| part.parse().unwrap_or(0)).collect()
    }
}

/// The engine in a folder that the person chose.
pub fn check_engine_folder(folder: &Path) -> Result<Engine, CompareError> {
    Engine::at(folder, "").ok_or(CompareError::NotAnEngine)
}

/// `\\host\share` and the like, also spelled with `/`.
fn leaves_the_drives(folder: &Path) -> bool {
    let text = folder.as_os_str().as_encoded_bytes();
    let is_slash = |at: usize| matches!(text.get(at), Some(b'/' | b'\\'));
    is_slash(0) && is_slash(1)
}

/// As text, so without a look at the folder. One that the person added is kept
/// in the long form of Windows, `\\?\UNC\host\share`.
fn spelled(folder: &Path) -> String {
    let text = folder.to_string_lossy().replace('/', "\\").to_lowercase();
    let text = text.trim_end_matches('\\');
    match text.strip_prefix(r"\\?\unc\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.trim_start_matches(r"\\?\").to_owned(),
    }
}

/// Where engines are written down.
#[derive(Debug, Clone, Default)]
pub struct EngineSources {
    /// `LauncherInstalled.dat`.
    pub launcher_file: PathBuf,
    /// Registered builds by their id.
    pub builds: BTreeMap<String, PathBuf>,
    /// Folders that the person added.
    pub added: Vec<PathBuf>,
}

impl EngineSources {
    /// Those of this computer. Not from `HKLM\SOFTWARE\EpicGames`: it keeps
    /// folders that are gone.
    pub fn of_this_computer(added: Vec<PathBuf>) -> Self {
        let data = std::env::var_os("ProgramData").map(PathBuf::from);
        let launcher = r"Epic\UnrealEngineLauncher\LauncherInstalled.dat";
        Self {
            launcher_file: data.unwrap_or_default().join(launcher),
            builds: registered_builds(),
            added,
        }
    }

    /// `UE_5.7` and its folder, for each engine of the launcher.
    fn launched(&self) -> Vec<(String, PathBuf)> {
        let list = read_json(&self.launcher_file);
        let list = list.as_ref().and_then(|v| v.get("InstallationList"));
        let text = |entry: &Value, name: &str| Some(entry.get(name)?.as_str()?.to_owned());
        list.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|e| Some((text(e, "AppName")?, text(e, "InstallLocation")?)))
            // The launcher lists plugins and games as well.
            .filter(|(app, _)| app.starts_with("UE_"))
            .map(|(app, folder)| (app, PathBuf::from(folder)))
            .collect()
    }

    /// Every engine that is there, each folder once, the newest first.
    pub fn installed(&self) -> Vec<Engine> {
        let mut found: Vec<Engine> = Vec::new();
        let launched = self.launched();
        let launched = launched
            .iter()
            .filter_map(|(app, folder)| Engine::at(folder, app.trim_start_matches("UE_")));
        let others = self.builds.values().chain(&self.added);
        for engine in launched.chain(others.filter_map(|folder| Engine::at(folder, ""))) {
            if !found.iter().any(|known| is_same(known, &engine)) {
                found.push(engine);
            }
        }
        found.sort_by_key(|engine| Reverse(engine.numbers()));
        found
    }

    fn names(&self, folder: &Path) -> bool {
        let launched = self.launched();
        let mut known = launched
            .iter()
            .map(|(_, folder)| folder)
            .chain(self.builds.values())
            .chain(&self.added);
        let folder = spelled(folder);
        known.any(|known| spelled(known) == folder)
    }

    /// The engine that `project` asks for. Never another version instead.
    pub fn engine_for(&self, project: &Project) -> Result<Engine, CompareError> {
        let missing = |version| CompareError::EngineNotFound { version };
        let home = project.file.parent().unwrap_or(Path::new(""));
        let folder = match &project.engine {
            EngineChoice::Version(version) => {
                return self
                    .engine_of_version(version)
                    .ok_or_else(|| missing(Some(version.clone())));
            }
            EngineChoice::Build(id) => {
                let known = self.builds.iter().find(|(k, _)| k.eq_ignore_ascii_case(id));
                return known
                    .and_then(|(_, folder)| Engine::at(folder, ""))
                    .ok_or_else(|| missing(None));
            }
            EngineChoice::Folder(folder) => {
                if leaves_the_drives(folder) && !self.names(folder) {
                    return Err(CompareError::EngineNotTrusted {
                        folder: folder.clone(),
                    });
                }
                Some(home.join(folder))
            }
            EngineChoice::InParents => home.ancestors().find_map(|folder| {
                let has = |name: &str| folder.join("Engine").join(name).is_dir();
                (has("Binaries") && has("Build")).then(|| folder.to_owned())
            }),
        };
        let engine = folder.and_then(|folder| Engine::at(&folder, ""));
        let engine = engine.ok_or_else(|| missing(None))?;
        if self.installed().iter().any(|known| is_same(known, &engine)) {
            Ok(engine)
        } else {
            Err(CompareError::EngineNotTrusted {
                folder: engine.folder,
            })
        }
    }

    fn engine_of_version(&self, version: &str) -> Option<Engine> {
        let app = format!("UE_{version}");
        let launched = self.launched();
        let mut launched = launched.iter().filter(|(name, _)| *name == app);
        launched
            .find_map(|(_, folder)| Engine::at(folder, version))
            .or_else(|| {
                // With the dot: 5.1 is not 5.10.
                let start = format!("{version}.");
                let added = self.added.iter().filter_map(|f| Engine::at(f, ""));
                added
                    .filter(|engine| engine.version.starts_with(&start))
                    .max_by_key(Engine::numbers)
            })
    }
}

fn is_same(a: &Engine, b: &Engine) -> bool {
    let key = |engine: &Engine| engine.folder.to_string_lossy().to_lowercase();
    key(a) == key(b)
}

#[cfg(windows)]
fn registered_builds() -> BTreeMap<String, PathBuf> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let builds = r"SOFTWARE\Epic Games\Unreal Engine\Builds";
    let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(builds) else {
        return BTreeMap::new();
    };
    key.enum_values()
        .flatten()
        .filter_map(|(id, _)| {
            let folder: String = key.get_value(&id).ok()?;
            Some((id, PathBuf::from(folder)))
        })
        .collect()
}

#[cfg(not(windows))]
fn registered_builds() -> BTreeMap<String, PathBuf> {
    BTreeMap::new()
}
