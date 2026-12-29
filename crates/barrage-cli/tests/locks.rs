//! `barrage locks`, `lock` and `unlock` with a stand-in for Keeper. The real
//! one is tested with its client in `services/keeper-contract`.
//!
//! The commands find it through variables that only development builds read.
#![cfg(debug_assertions)]

#[path = "../../barrage-git/tests/support/mod.rs"]
mod support;

use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

use barrage_store::{KeeperLink, OwnGrant, Store, TakenWith};
use serde_json::{Value, json};
use support::TestRepo;
use uuid::Uuid;

const REPO: Uuid = Uuid::from_u128(7);
const ME: Uuid = Uuid::from_u128(1);
const SARA: Uuid = Uuid::from_u128(2);
const HERO: &str = "Content/Hero.uasset";
const DOOR: &str = "Content/Door.uasset";

#[derive(Default)]
struct Keeper {
    locks: Vec<Value>,
    next: u128,
    /// A database to break once a lock was granted.
    breaks: Option<PathBuf>,
}

impl Keeper {
    fn grant(&mut self, path: &str, owner: Uuid, note: &Value) -> Value {
        self.next += 1;
        let same = |lock: &Value| {
            let held = lock["path"].as_str().unwrap();
            held.eq_ignore_ascii_case(path)
        };
        self.locks.retain(|lock| !same(lock));
        let lock = json!({
            "id": Uuid::from_u128(self.next + 100),
            "path": path,
            "owner_oid": owner,
            "owner_name": if owner == ME { "Omar" } else { "Sara" },
            "note": note,
            "created_at": "2026-12-01T10:00:00Z",
            "confirmed_at": "2026-12-01T10:00:00Z",
        });
        self.locks.push(lock.clone());
        lock
    }

    fn answer(&mut self, method: &str, body: &Value) -> (u16, Value) {
        let others = |lock: &&Value| lock["owner_oid"] != json!(ME);
        let refused = |code: &str, locks: Vec<Value>| {
            (
                409,
                json!({ "error": { "code": code, "conflicts": locks } }),
            )
        };
        match method {
            "GET" => (200, json!({ "locks": self.locks })),
            "POST" => {
                let paths: Vec<&str> = body["paths"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|path| path.as_str().unwrap())
                    .collect();
                let taken: Vec<Value> = self
                    .locks
                    .iter()
                    .filter(others)
                    .filter(|lock| paths.contains(&lock["path"].as_str().unwrap()))
                    .cloned()
                    .collect();
                if !taken.is_empty() {
                    return refused("locked", taken);
                }
                let locks: Vec<Value> = paths
                    .iter()
                    .map(|path| self.grant(path, ME, &body["note"]))
                    .collect();
                if let Some(file) = &self.breaks {
                    std::fs::write(file, "no database ".repeat(400)).unwrap();
                }
                (200, json!({ "locks": locks }))
            }
            "DELETE" => {
                let named = body["locks"].as_array().unwrap();
                let is_named = |lock: &Value| named.iter().any(|n| n["id"] == lock["id"]);
                let (gone, kept): (Vec<_>, Vec<_>) = self.locks.drain(..).partition(is_named);
                self.locks = kept;
                (200, json!({ "released": gone }))
            }
            _ => (404, json!({ "error": { "code": "not_found" } })),
        }
    }
}

fn serve(stream: TcpStream, keeper: &Mutex<Keeper>) {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let mut words = first.split(' ');
    let (Some(method), Some(path)) = (words.next(), words.next()) else {
        return;
    };
    let (mut length, mut is_signed_in) = (0, false);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.trim_end();
        let Some((name, value)) = line.split_once(": ") else {
            break;
        };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().unwrap(),
            "authorization" => is_signed_in = value == "Bearer test-token",
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body = serde_json::from_slice(&body).unwrap_or_default();
    let (status, answer) = if path == format!("/v1/repos/{REPO}/locks") && is_signed_in {
        keeper.lock().unwrap().answer(method, &body)
    } else {
        (404, json!({ "error": { "code": "not_found" } }))
    };
    let answer = answer.to_string();
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        answer.len()
    );
    let _ = reader.get_mut().write_all((head + &answer).as_bytes());
}

struct Linked {
    repo: TestRepo,
    root: PathBuf,
    keeper: Arc<Mutex<Keeper>>,
}

impl Linked {
    fn new() -> Self {
        let repo = TestRepo::new();
        repo.write(".gitattributes", b"*.uasset lockable\n");
        repo.write(HERO, b"hero\n");
        repo.write(DOOR, b"door\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "assets"]);
        repo.git(&["push", "-q", "origin", "main"]);
        let keeper = Arc::new(Mutex::new(Keeper::default()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::clone(&keeper);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &shared);
            }
        });
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let root = runtime.block_on(repo.cli()).root().to_path_buf();
        let this = Self { repo, root, keeper };
        let link = KeeperLink {
            address: format!("http://127.0.0.1:{port}"),
            repo_id: Some(REPO.to_string()),
        };
        this.store().set_keeper_link(&this.root, &link).unwrap();
        this
    }

    fn store_file(&self) -> PathBuf {
        self.repo.home().join("gate.db")
    }

    fn store(&self) -> Store {
        Store::open(&self.store_file()).unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_barrage"));
        command
            .arg("--json")
            .args(args)
            .current_dir(self.repo.work.path())
            .envs(support::hermetic_env(self.repo.home()))
            .env("BARRAGE_TEST_STORE", self.store_file())
            .env("BARRAGE_TEST_TOKEN", "test-token")
            .env("BARRAGE_TEST_ME", ME.to_string())
            .stdin(Stdio::null());
        command
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (code, mut answer) = document(self.command(args));
        assert_eq!(code, 0, "{args:?}: {answer}");
        answer["data"].take()
    }

    /// The message of a failure with this exit code and error code.
    fn fails(&self, args: &[&str], exit: i32, code: &str) -> String {
        failed(self.command(args), exit, code)
    }

    /// The file and where it is held, for each lock.
    fn held(&self) -> Vec<(String, String)> {
        let answer = self.ok(&["locks"]);
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let locks = answer["locks"].as_array().unwrap().iter();
        locks
            .map(|l| (text(&l["path"]), text(&l["held"])))
            .collect()
    }

    fn is_read_only(&self, path: &str) -> bool {
        let file = self.repo.work.path().join(path);
        std::fs::metadata(file).unwrap().permissions().readonly()
    }

    fn grant(&self, path: &str, owner: Uuid) -> String {
        let lock = self.keeper.lock().unwrap().grant(path, owner, &Value::Null);
        lock["id"].as_str().unwrap().to_owned()
    }
}

impl Drop for Linked {
    /// Windows deletes no folder with a read-only file in it.
    fn drop(&mut self) {
        let paths = [HERO, DOOR].map(|path| barrage_core::RepoPath::parse(path).unwrap());
        barrage_lfs::set_read_only(self.repo.work.path(), &paths, false);
    }
}

fn document(mut command: Command) -> (i32, Value) {
    let out = command.output().unwrap();
    let answer = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code().unwrap(), answer)
}

fn failed(command: Command, exit: i32, code: &str) -> String {
    let (actual, answer) = document(command);
    let error = &answer["error"];
    assert_eq!((actual, &error["code"]), (exit, &json!(code)), "{answer}");
    error["message"].as_str().unwrap().to_owned()
}

fn pair(path: &str, held: &str) -> (String, String) {
    (path.to_owned(), held.to_owned())
}

#[test]
fn a_lock_is_taken_listed_and_given_back() {
    let linked = Linked::new();
    assert!(linked.held().is_empty());
    let answer = linked.ok(&["lock", HERO, "content/HERO.uasset", "--note", "new hair"]);
    assert_eq!(answer["locked"].as_array().unwrap().len(), 1);
    assert_eq!(answer["locked"][0]["note"], "new hair");
    assert_eq!(answer["locked"][0]["since"], "2026-12-01T10:00:00+00:00");
    assert_eq!(linked.held(), [pair(HERO, "here")]);

    // Asking again changes nothing, also not the id.
    let again = linked.ok(&["lock", HERO]);
    assert_eq!(again["locked"], json!([]));
    assert_eq!(again["alreadyLocked"][0]["path"], HERO);
    assert_eq!(linked.keeper.lock().unwrap().next, 1);

    let answer = linked.ok(&["unlock", HERO, DOOR]);
    assert_eq!(answer, json!({ "unlocked": [HERO], "notLocked": [DOOR] }));
    assert!(linked.held().is_empty());
    assert!(linked.is_read_only(HERO));
    linked.ok(&["lock", HERO]);
    assert!(!linked.is_read_only(HERO));
}

#[test]
fn the_lock_of_somebody_else_is_named_and_stays() {
    let linked = Linked::new();
    linked.grant(HERO, SARA);
    let message = linked.fails(&["lock", DOOR, HERO], 3, "locked");
    assert!(
        message.contains(HERO) && message.contains("Sara"),
        "{message}"
    );
    assert!(!message.contains(DOOR), "{message}");
    linked.fails(&["unlock", HERO], 3, "locked");
    assert_eq!(linked.held(), [pair(HERO, "other")]);
    assert_eq!(linked.ok(&["locks", "--mine"])["total"], 0);
    assert_eq!(linked.ok(&["locks", "--folder", "content/"])["total"], 1);
    assert_eq!(linked.ok(&["locks", "--folder", "Cont"])["total"], 0);
}

#[test]
fn a_lock_from_another_computer_is_moved_only_by_locking() {
    let linked = Linked::new();
    linked.grant(HERO, ME);
    assert_eq!(linked.held(), [pair(HERO, "elsewhere")]);
    linked.fails(&["unlock", HERO], 3, "lock_elsewhere");
    let answer = linked.ok(&["lock", HERO, DOOR]);
    assert_eq!(answer["movedHere"], json!([HERO]));
    assert_eq!(linked.held().len(), 2);
    assert!(linked.held().iter().all(|(_, held)| held == "here"));
}

#[test]
fn a_lock_from_another_computer_is_never_lost_on_the_way() {
    let linked = Linked::new();
    let other = linked.repo.clone_second();
    other.write(HERO, b"newer\n");
    other.git(&["commit", "-qam", "newer"]);
    other.git(&["push", "-q", "origin", "main"]);
    linked.grant(HERO, ME);
    linked.fails(&["lock", DOOR, HERO], 3, "old_copy");
    assert_eq!(linked.held(), [pair(HERO, "elsewhere")]);
    assert_eq!(linked.keeper.lock().unwrap().next, 1, "nothing was moved");

    // The lock cannot be written down here: only the new one is given back.
    linked.ok(&["pull"]);
    linked.keeper.lock().unwrap().breaks = Some(linked.store_file());
    let message = linked.fails(&["lock", DOOR, HERO], 1, "io");
    assert!(
        message.contains(HERO) && !message.contains(DOOR),
        "{message}"
    );
    let keeper = linked.keeper.lock().unwrap();
    assert_eq!(keeper.locks.len(), 1);
    assert_eq!(keeper.locks[0]["path"], HERO);
}

#[test]
fn a_lock_taken_in_the_window_is_not_given_back_by_the_way() {
    let linked = Linked::new();
    let grant = OwnGrant {
        lock_id: linked.grant(HERO, ME),
        taken_with: TakenWith::Gate,
    };
    linked
        .store()
        .add_own_grants(&linked.root, &[grant])
        .unwrap();
    // Locking it here as well does not make it ours.
    linked.ok(&["lock", HERO]);
    linked.fails(&["unlock", HERO], 3, "taken_in_gate");
    linked.ok(&["unlock", HERO, "--taken-in-gate"]);
    assert!(linked.held().is_empty());
    assert!(linked.store().own_grants(&linked.root).unwrap().is_empty());
}

#[test]
fn an_old_copy_or_a_free_file_is_not_locked() {
    let linked = Linked::new();
    let other = linked.repo.clone_second();
    other.write(HERO, b"newer\n");
    other.git(&["commit", "-qam", "newer"]);
    other.git(&["push", "-q", "origin", "main"]);
    let message = linked.fails(&["lock", HERO, DOOR], 3, "old_copy");
    assert!(
        message.contains(HERO) && !message.contains(DOOR),
        "{message}"
    );
    assert!(linked.held().is_empty());
    linked.fails(&["lock", "README.md"], 1, "not_protected");
    linked.ok(&["pull"]);
    linked.ok(&["lock", HERO]);
}

#[test]
fn unmerged_work_keeps_its_lock_until_a_person_decides() {
    let linked = Linked::new();
    linked.ok(&["lock", HERO, DOOR]);
    linked.repo.git(&["switch", "-qc", "mine"]);
    linked.repo.write(HERO, b"my work\n");
    linked.fails(&["unlock", HERO], 3, "unmerged_work");
    linked.repo.git(&["commit", "-qam", "work"]);
    let message = linked.fails(&["unlock", HERO, DOOR], 3, "unmerged_work");
    assert!(!message.contains(DOOR), "{message}");
    linked.ok(&["unlock", DOOR]);
    // Somebody merges it on the server.
    linked.repo.git(&["push", "-q", "origin", "mine:main"]);
    linked.ok(&["unlock", HERO]);

    linked.ok(&["lock", HERO]);
    linked.repo.write(HERO, b"more\n");
    linked.ok(&["unlock", HERO, "--before-merge"]);
    assert!(!linked.is_read_only(HERO), "it holds work");
}

#[test]
fn what_is_missing_is_named() {
    let linked = Linked::new();
    let mut command = linked.command(&["locks"]);
    command.env_remove("BARRAGE_TEST_TOKEN");
    failed(command, 1, "sign_in_needed");
    let mut command = linked.command(&["lock", HERO]);
    command.env_remove("BARRAGE_TEST_STORE");
    failed(command, 1, "not_linked");
    let link = KeeperLink {
        address: "http://127.0.0.1:1".to_owned(),
        repo_id: Some(REPO.to_string()),
    };
    linked.store().set_keeper_link(&linked.root, &link).unwrap();
    linked.fails(&["lock", HERO], 4, "locks_unavailable");
    // Not offered as long as they work for nobody.
    let all = linked.ok(&["describe"]).to_string();
    assert!(!all.contains("\"unlock\"") && !all.contains("not_linked"));
}
