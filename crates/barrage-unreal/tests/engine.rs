//! Which project an asset belongs to, and which engine opens it.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use barrage_unreal::{
    CompareError, Engine, EngineChoice, EngineSources, Project, check_engine_folder, find_project,
};
use tempfile::TempDir;

const BUILD: &str = "{0B1C2D3E-4F50-4617-8899-AABBCCDDEEFF}";

fn write(file: PathBuf, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, bytes).unwrap();
}

fn found(asset: &Path) -> Result<PathBuf, String> {
    find_project(asset)
        .map(|project| project.file)
        .map_err(|e| e.to_string())
}

#[test]
fn the_nearest_project_above_an_asset_is_its_project() {
    let dir = tempfile::tempdir().unwrap();
    let at = |path: &str| dir.path().join(path);
    let project = r#"{"EngineAssociation":"5.7"}"#;
    write(at("outer/Outer.uproject"), project);
    write(at("outer/Sub/Inner.uproject"), project);
    write(at("named/alpha.uproject"), project);
    write(at("named/Named.uproject"), project);
    write(at("first/Beta.uproject"), project);
    write(at("first/alpha.uproject"), project);
    // A folder of this name is no project.
    fs::create_dir_all(at("first/Content/Trap.uproject")).unwrap();
    write(at("مشروع/لعبة.uproject"), project);
    for (asset, file) in [
        ("outer/Content/BP.uasset", "outer/Outer.uproject"),
        ("outer/Sub/Content/BP.uasset", "outer/Sub/Inner.uproject"),
        ("outer/Plugins/T/Content/BP.uasset", "outer/Outer.uproject"),
        // Its folder is gone.
        ("outer/Content/Gone/BP.uasset", "outer/Outer.uproject"),
        ("named/Content/BP.uasset", "named/Named.uproject"),
        ("first/Content/BP.uasset", "first/alpha.uproject"),
        ("مشروع/Content/BP.uasset", "مشروع/لعبة.uproject"),
    ] {
        assert_eq!(found(&at(asset)), Ok(at(file)), "{asset}");
    }
    write(at("outer/Broken/Game.uproject"), "{");
    let broken = find_project(&at("outer/Broken/Content/BP.uasset"));
    assert!(matches!(broken, Err(CompareError::NoProject)), "{broken:?}");
}

#[test]
fn a_project_is_read_in_every_encoding_of_unreal() {
    let dir = tempfile::tempdir().unwrap();
    let text = r#"{"EngineAssociation":" 5.7 "}"#;
    let wide = |order: fn(u16) -> [u8; 2]| -> Vec<u8> {
        "\u{feff}"
            .encode_utf16()
            .chain(text.encode_utf16())
            .flat_map(order)
            .collect()
    };
    let file = dir.path().join("Game.uproject");
    let marked = format!("\u{feff}{text}").into_bytes();
    for bytes in [
        text.as_bytes().to_vec(),
        marked,
        wide(u16::to_le_bytes),
        wide(u16::to_be_bytes),
    ] {
        fs::write(&file, bytes).unwrap();
        let project = find_project(&dir.path().join("BP.uasset")).unwrap();
        assert_eq!(project.engine, EngineChoice::Version("5.7".to_owned()));
    }
}

/// Engines as folders of the test, and what this computer would know of them.
struct Computer {
    dir: TempDir,
    sources: EngineSources,
}

impl Computer {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let this = Self {
            dir,
            sources: EngineSources::default(),
        };
        this.engine("UE_5.7", Some((5, 7, 4)));
        this.engine("source build", Some((5, 8, 0)));
        this.engine("no version file", None);
        this.engine("unknown", Some((5, 7, 4)));
        this.engine("5.6 added", Some((5, 6, 1)));
        this.engine("5.10", Some((5, 10, 0)));
        write(this.at("UE_4.27/Engine/Binaries/Win64/UE4Editor.exe"), "");
        let entry = |app: &str, folder: &str| {
            let folder = this.at(folder);
            serde_json::json!({ "AppName": app, "InstallLocation": folder })
        };
        let list = serde_json::json!({ "InstallationList": [
            entry("SomePlugin_5.7", "unknown"),
            entry("UE_5.7", "UE_5.7"),
            entry("UE_5.3", "no version file"),
            entry("UE_5.6", "gone"),
            entry("UE_4.27", "UE_4.27"),
        ]});
        let launcher_file = this.at("LauncherInstalled.dat");
        write(launcher_file.clone(), list.to_string());
        let builds = BTreeMap::from([(BUILD.to_owned(), this.at("source build"))]);
        Self {
            sources: EngineSources {
                launcher_file,
                builds,
                added: vec![this.at("5.6 added"), this.at("5.10")],
            },
            ..this
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn engine(&self, name: &str, version: Option<(u32, u32, u32)>) {
        write(
            self.at(name).join("Engine/Binaries/Win64/UnrealEditor.exe"),
            "",
        );
        if let Some((major, minor, patch)) = version {
            let about = serde_json::json!({
                "MajorVersion": major, "MinorVersion": minor, "PatchVersion": patch
            });
            let file = self.at(name).join("Engine/Build/Build.version");
            write(file, about.to_string());
        }
    }

    /// Asks for the engine of a project at `at` with this association.
    fn ask(&self, at: &str, association: &str) -> Result<Engine, CompareError> {
        let about = serde_json::json!({ "EngineAssociation": association });
        write(self.at(at).join("Game.uproject"), about.to_string());
        let project: Project = find_project(&self.at(at).join("Content/BP.uasset")).unwrap();
        self.sources.engine_for(&project)
    }

    fn version(&self, association: &str) -> Result<String, String> {
        self.ask("Game", association)
            .map(|engine| engine.version)
            .map_err(|e| e.to_string())
    }
}

#[test]
fn a_project_gets_the_engine_it_asks_for_and_never_another() {
    let computer = Computer::new();
    let fine = |text: &str| Ok(text.to_owned());
    assert_eq!(computer.version("5.7"), fine("5.7.4"));
    // The folder of the launcher is gone; the person added another one.
    assert_eq!(computer.version("5.6"), fine("5.6.1"));
    assert_eq!(computer.version("5.10"), fine("5.10.0"));
    // The engine does not say its version.
    assert_eq!(computer.version("5.3"), fine("5.3"));
    assert_eq!(computer.version(BUILD), fine("5.8.0"));
    assert_eq!(computer.version(&BUILD.to_lowercase()), fine("5.8.0"));
    assert_eq!(computer.version("../source build"), fine("5.8.0"));
    for missing in ["5.1", "5.5", "4.27"] {
        let error = computer.version(missing).unwrap_err();
        assert!(
            error.contains(&format!("Unreal Engine {missing}")),
            "{error}"
        );
    }
    let other = "{00000000-0000-0000-0000-000000000000}";
    for missing in [other, "../nothing here", ""] {
        let error = computer.version(missing).unwrap_err();
        assert!(error.contains("build of its own"), "{missing}: {error}");
    }
    let empty = EngineSources::default();
    assert!(empty.installed().is_empty());
}

#[test]
fn an_engine_that_only_the_repository_names_is_not_trusted() {
    let mut computer = Computer::new();
    let refused = |answer: Result<Engine, CompareError>| {
        let Err(CompareError::EngineNotTrusted { folder }) = answer else {
            panic!("{answer:?}")
        };
        assert!(folder.ends_with("unknown"), "{folder:?}");
    };
    refused(computer.ask("Game", "../unknown"));
    // An empty name means the engine around the project.
    refused(computer.ask("unknown/Games/A", ""));
    computer.sources.added.push(computer.at("unknown"));
    for (at, name) in [("Game", "../unknown"), ("unknown/Games/A", "")] {
        assert_eq!(computer.ask(at, name).unwrap().version, "5.7.4");
    }
    assert_eq!(
        computer.ask("source build/Games/B", "").unwrap().version,
        "5.8.0"
    );
}

#[test]
fn a_name_that_leads_to_another_computer_is_not_looked_at() {
    let mut computer = Computer::new();
    // Nothing is there: whoever looked would answer that it was not found.
    let away = [
        r"\\127.0.0.1\no share\UE",
        "//127.0.0.1/no share/UE",
        r"\/127.0.0.1\no share\UE",
        r"\\?\UNC\127.0.0.1\no share\UE",
    ];
    for name in away {
        let answer = computer.ask("Game", name);
        let is_refused = matches!(&answer, Err(CompareError::EngineNotTrusted { .. }));
        assert!(is_refused, "{name}: {answer:?}");
    }
    // One that the person added is asked for. It is kept in the long form.
    computer.sources.added.push(PathBuf::from(away[3]));
    let answer = computer.ask("Game", "//127.0.0.1/No Share/UE/");
    assert!(
        matches!(answer, Err(CompareError::EngineNotFound { .. })),
        "{answer:?}"
    );
}

#[test]
fn each_engine_is_listed_once_and_a_folder_without_the_editor_is_none() {
    let mut computer = Computer::new();
    computer.sources.added.push(computer.at("UE_5.7"));
    let versions: Vec<String> = computer
        .sources
        .installed()
        .into_iter()
        .map(|engine| engine.version)
        .collect();
    assert_eq!(versions, ["5.10.0", "5.8.0", "5.7.4", "5.6.1", "5.3"]);
    let refused = check_engine_folder(&computer.at("UE_4.27"));
    assert!(
        matches!(refused, Err(CompareError::NotAnEngine)),
        "{refused:?}"
    );
    let fine = check_engine_folder(&computer.at("5.10")).unwrap();
    assert_eq!(fine.version, "5.10.0");
}
