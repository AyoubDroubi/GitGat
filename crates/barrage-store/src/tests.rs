use super::*;

fn lock(path: &str, owner: &str) -> CachedLock {
    CachedLock {
        id: format!("id of {path}"),
        path: RepoPath::parse(path).unwrap(),
        owner_oid: owner.into(),
        owner_name: "Ayoub".into(),
        note: None,
        created_at: 100,
        confirmed_at: 200,
    }
}

fn version(s: &Store) -> i64 {
    s.conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn store_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Store>();
}

#[test]
fn migrations_set_user_version_and_do_not_rerun() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("g.db");
    let s = Store::open(&db).unwrap();
    assert_eq!(version(&s), 4);
    s.set_setting("k", "v").unwrap();
    drop(s);
    // Reopen: a re-run of `CREATE TABLE` would fail; data must survive.
    let s = Store::open(&db).unwrap();
    assert_eq!(version(&s), 4);
    assert_eq!(s.get_setting("k").unwrap().as_deref(), Some("v"));
}

#[test]
fn pragmas_are_applied() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(&dir.path().join("g.db")).unwrap();
    let mode: String = s
        .conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
    let fk: i64 = s
        .conn
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 1);
    let bt: i64 = s
        .conn
        .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
        .unwrap();
    assert_eq!(bt, 5000);
}

#[test]
fn recents_are_newest_first_and_limited() {
    let s = Store::open_in_memory().unwrap();
    for (p, t) in [("/a", 10), ("/b", 30), ("/c", 20)] {
        s.conn
            .execute(
                "INSERT INTO recent_repos (path, last_opened) VALUES (?1, ?2)",
                params![p, t],
            )
            .unwrap();
    }
    let r = s.recents(2).unwrap();
    assert_eq!(
        r.iter()
            .map(|x| x.path.to_str().unwrap())
            .collect::<Vec<_>>(),
        ["/b", "/c"]
    );
    assert_eq!(r[0].last_opened, 30);
}

#[test]
fn touch_recent_upserts() {
    let s = Store::open_in_memory().unwrap();
    s.conn
        .execute("INSERT INTO recent_repos VALUES ('/a', 1)", [])
        .unwrap();
    s.touch_recent(Path::new("/a")).unwrap();
    s.touch_recent(Path::new("/b")).unwrap();
    let r = s.recents(10).unwrap();
    assert_eq!(r.len(), 2);
    assert!(r.iter().all(|x| x.last_opened > 1));
}

#[test]
fn settings_round_trip_and_overwrite() {
    let s = Store::open_in_memory().unwrap();
    assert_eq!(s.get_setting("theme").unwrap(), None);
    s.set_setting("theme", "dark").unwrap();
    s.set_setting("theme", "light").unwrap();
    assert_eq!(s.get_setting("theme").unwrap().as_deref(), Some("light"));
}

#[test]
fn a_typed_message_is_kept_for_each_repository() {
    let s = Store::open_in_memory().unwrap();
    let (game, tools) = (Path::new("C:/game"), Path::new("C:/tools"));
    s.touch_recent(game).unwrap();
    s.touch_recent(tools).unwrap();
    assert_eq!(s.typed_message(game).unwrap(), None);
    let half = TypedMessage {
        summary: "نصف رسالة".into(),
        description: "why".into(),
    };
    assert!(s.keep_message(game, &half).unwrap());
    assert_eq!(s.typed_message(game).unwrap(), Some(half));
    assert_eq!(s.typed_message(tools).unwrap(), None);
    // Opening it again keeps the text.
    s.touch_recent(game).unwrap();
    assert!(s.typed_message(game).unwrap().is_some());
    // An empty one leaves nothing behind.
    s.keep_message(game, &TypedMessage::default()).unwrap();
    assert_eq!(s.typed_message(game).unwrap(), None);
}

#[test]
fn a_forgotten_repository_is_put_back_where_it_was() {
    let s = Store::open_in_memory().unwrap();
    let game = RecentRepo {
        path: PathBuf::from("C:/game"),
        last_opened: 7,
    };
    let half = TypedMessage {
        summary: "half".into(),
        description: String::new(),
    };
    s.put_back_recent(&game, Some(&half)).unwrap();
    assert_eq!(s.recents(10).unwrap(), std::slice::from_ref(&game));
    assert_eq!(s.typed_message(&game.path).unwrap(), Some(half));
    // Opened again before the Undo: the newer entry stays.
    s.touch_recent(&game.path).unwrap();
    s.put_back_recent(&game, Some(&TypedMessage::default()))
        .unwrap();
    assert!(s.recents(10).unwrap()[0].last_opened > 7);
    assert!(s.typed_message(&game.path).unwrap().is_some());
}

#[test]
fn a_forgotten_repository_leaves_no_message() {
    let s = Store::open_in_memory().unwrap();
    let game = Path::new("C:/game");
    let half = TypedMessage {
        summary: "half".into(),
        description: String::new(),
    };
    assert!(!s.keep_message(game, &half).unwrap(), "never opened");
    s.touch_recent(game).unwrap();
    s.keep_message(game, &half).unwrap();
    s.remove_recent(game).unwrap();
    s.touch_recent(game).unwrap();
    assert_eq!(s.typed_message(game).unwrap(), None);
}

#[test]
fn journal_ids_increase() {
    let s = Store::open_in_memory().unwrap();
    let e = JournalEntry {
        repo: PathBuf::from("C:/repo/مستوى"),
        operation: "push".into(),
        detail: "main".into(),
        outcome: "ok".into(),
    };
    let a = s.journal_append(&e).unwrap();
    let b = s.journal_append(&e).unwrap();
    assert!(b > a);
}

#[test]
fn lock_cache_replaces_and_keeps_display_case() {
    let s = Store::open_in_memory().unwrap();
    assert_eq!(s.cached_locks("r1").unwrap(), (vec![], None));
    s.replace_lock_cache("r1", &[lock("Content/Hero.uasset", "u1")], 500)
        .unwrap();
    s.replace_lock_cache("r2", &[lock("Other.uasset", "u2")], 600)
        .unwrap();
    s.replace_lock_cache(
        "r1",
        &[
            lock("Content/A.uasset", "u1"),
            lock("content/a.UASSET", "u3"),
        ],
        700,
    )
    .unwrap();
    let (locks, at) = s.cached_locks("r1").unwrap();
    assert_eq!(at, Some(700));
    assert_eq!(
        locks.len(),
        1,
        "case-insensitive unique, replaced not appended"
    );
    assert_eq!(locks[0].path.as_str(), "content/a.UASSET");
    assert_eq!(s.cached_locks("r2").unwrap().1, Some(600));
    // An empty list still records a fetch.
    s.replace_lock_cache("r1", &[], 800).unwrap();
    assert_eq!(s.cached_locks("r1").unwrap(), (vec![], Some(800)));
}

#[test]
fn a_cached_lock_comes_back_whole() {
    let s = Store::open_in_memory().unwrap();
    let noted = CachedLock {
        note: Some("new hair".into()),
        ..lock("Content/Hero.uasset", "u1")
    };
    let plain = lock("Content/Zoo.uasset", "u2");
    s.replace_lock_cache("r", &[noted.clone(), plain.clone()], 500)
        .unwrap();
    assert_eq!(
        s.cached_locks("r").unwrap(),
        (vec![noted, plain], Some(500))
    );
}

/// A database as version 0.1.1 leaves it.
fn database_of_0_1_1(db: &Path) {
    let conn = Connection::open(db).unwrap();
    conn.execute_batch(migrations::MIGRATIONS[0]).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         INSERT INTO recent_repos VALUES ('C:/game', 7);
         INSERT INTO settings VALUES ('k', 'v');
         INSERT INTO lock_cache VALUES ('r', 'a', 'A', 'u', 'n', 1);
         INSERT INTO lock_cache_meta VALUES ('r', 42);
         PRAGMA user_version = 1;",
    )
    .unwrap();
}

#[test]
fn a_database_of_0_1_1_keeps_recents_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("g.db");
    database_of_0_1_1(&db);
    let s = Store::open(&db).unwrap();
    assert_eq!(s.recents(10).unwrap()[0].path, Path::new("C:/game"));
    assert_eq!(s.get_setting("k").unwrap().as_deref(), Some("v"));
    // Never "fetched, and nobody holds a lock": that was not asked.
    assert_eq!(s.cached_locks("r").unwrap(), (vec![], None));
}

#[test]
fn the_old_state_is_kept_before_a_migration() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("g.db");
    // Open while the copy is made, so its rows are still in the -wal file.
    database_of_0_1_1(&db);
    let other = Connection::open(&db).unwrap();
    other
        .execute("INSERT INTO settings VALUES ('late', 'x')", [])
        .unwrap();
    assert_eq!(Store::open(&db).unwrap().backup_error(), None);

    let old = Connection::open(backup_path(&db, 1)).unwrap();
    assert_eq!(migrations::version(&old).unwrap(), 1);
    let settings: i64 = old
        .query_row("SELECT count(*) FROM settings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(settings, 2);
    // The table of 0.1.1, which the migration replaces.
    old.query_row("SELECT owner_name FROM lock_cache", [], |_| Ok(()))
        .unwrap();
}

#[test]
fn nothing_is_copied_without_a_migration() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("g.db");
    drop(Store::open(&db).unwrap());
    drop(Store::open(&db).unwrap());
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["g.db"]);
}

#[test]
fn a_copy_that_cannot_be_written_does_not_stop_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("g.db");
    database_of_0_1_1(&db);
    std::fs::create_dir(backup_path(&db, 1)).unwrap();
    std::fs::write(backup_path(&db, 1).join("x"), b"").unwrap();
    let store = Store::open(&db).unwrap();
    assert_eq!(version(&store), 4);
    assert!(store.backup_error().is_some());
    // The next start migrates nothing, so it has nothing to say.
    drop(store);
    assert_eq!(Store::open(&db).unwrap().backup_error(), None);
}

#[test]
fn two_programs_can_open_an_old_database_at_once() {
    let dir = tempfile::tempdir().unwrap();
    for round in 0..10 {
        let db = dir.path().join(format!("{round}.db"));
        database_of_0_1_1(&db);
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            let open = || {
                start.wait();
                Store::open(&db).map(|store| version(&store))
            };
            let opened: Vec<_> = (0..4).map(|_| scope.spawn(open)).collect();
            for store in opened {
                assert_eq!(store.join().unwrap().unwrap(), 4);
            }
        });
        let old = Connection::open(backup_path(&db, 1)).unwrap();
        assert_eq!(migrations::version(&old).unwrap(), 1);
    }
}

#[test]
fn a_repository_is_linked_to_one_keeper() {
    let s = Store::open_in_memory().unwrap();
    let (game, other) = (Path::new("C:/game"), Path::new("C:/other"));
    assert_eq!(s.keeper_link(game).unwrap(), None);
    let mut link = KeeperLink {
        address: "https://keeper.example.com".into(),
        repo_id: None,
    };
    s.set_keeper_link(game, &link).unwrap();
    assert_eq!(s.keeper_link(game).unwrap().as_ref(), Some(&link));
    link.repo_id = Some("0001".into());
    s.set_keeper_link(game, &link).unwrap();
    assert_eq!(s.keeper_link(game).unwrap(), Some(link));
    assert_eq!(s.keeper_link(other).unwrap(), None);
    assert!(s.remove_keeper_link(game).unwrap());
    assert!(!s.remove_keeper_link(game).unwrap());
    assert_eq!(s.keeper_link(game).unwrap(), None);
}

#[test]
fn each_clone_remembers_the_locks_it_took() {
    let s = Store::open_in_memory().unwrap();
    let (game, other) = (Path::new("C:/game"), Path::new("C:/other"));
    let grant = |lock_id: &str, taken_with| OwnGrant {
        lock_id: lock_id.into(),
        taken_with,
    };
    let (one, two) = (
        grant("0001", TakenWith::Gate),
        grant("0002", TakenWith::Cli),
    );
    s.add_own_grants(game, &[one.clone(), two.clone()]).unwrap();
    s.add_own_grants(game, std::slice::from_ref(&one)).unwrap();
    assert_eq!(s.own_grants(game).unwrap(), [one.clone(), two.clone()]);
    assert_eq!(s.own_grants(other).unwrap(), []);
    s.remove_own_grants(other, &["0001"]).unwrap();
    s.remove_own_grants(game, &["0001", "0003"]).unwrap();
    assert_eq!(s.own_grants(game).unwrap(), [two]);

    // Another Keeper gave none of them.
    let link = |address: &str| KeeperLink {
        address: address.into(),
        repo_id: Some("0001".into()),
    };
    s.set_keeper_link(game, &link("https://one.example.com"))
        .unwrap();
    s.set_keeper_link(game, &link("https://two.example.com"))
        .unwrap();
    assert_eq!(s.own_grants(game).unwrap(), []);
    s.add_own_grants(game, &[one]).unwrap();
    s.remove_keeper_link(game).unwrap();
    assert_eq!(s.own_grants(game).unwrap(), []);
}

/// Another Keeper has other locks, also for the same repository.
#[test]
fn cached_locks_do_not_outlive_their_keeper() {
    let s = Store::open_in_memory().unwrap();
    let game = Path::new("C:/game");
    let link = |address: &str| KeeperLink {
        address: address.into(),
        repo_id: Some("0001".into()),
    };
    let known = || s.cached_locks("0001").unwrap().1;

    s.set_keeper_link(game, &link("https://one.example.com"))
        .unwrap();
    s.replace_lock_cache("0001", &[], 5).unwrap();
    s.replace_lock_cache("0002", &[], 5).unwrap();
    s.set_keeper_link(game, &link("https://one.example.com"))
        .unwrap();
    assert_eq!(known(), Some(5), "nothing has changed");

    s.set_keeper_link(game, &link("https://two.example.com"))
        .unwrap();
    assert_eq!(known(), None);

    s.replace_lock_cache("0001", &[], 6).unwrap();
    s.remove_keeper_link(game).unwrap();
    assert_eq!(known(), None);
    assert_eq!(
        s.cached_locks("0002").unwrap().1,
        Some(5),
        "of another repository"
    );
}

#[cfg(unix)]
#[test]
fn non_utf8_path_is_rejected() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let s = Store::open_in_memory().unwrap();
    let p = Path::new(OsStr::from_bytes(b"/bad/\xff"));
    assert!(matches!(s.touch_recent(p), Err(StoreError::NonUtf8Path(_))));
}

/// Rule: a column is rejected when its name contains `token`, `secret` or
/// `password`, or has `pat` as a whole underscore-separated word. (A plain
/// substring check for `pat` would wrongly reject `path`.)
fn is_secret_like(col: &str) -> bool {
    let c = col.to_lowercase();
    c.contains("token")
        || c.contains("secret")
        || c.contains("password")
        || c.split('_').any(|w| w == "pat")
}

#[test]
fn secret_column_rule_allows_path_but_catches_pat() {
    assert!(!is_secret_like("path"));
    assert!(!is_secret_like("path_key"));
    assert!(is_secret_like("pat"));
    assert!(is_secret_like("user_PAT"));
    assert!(is_secret_like("AccessToken"));
}

#[test]
fn schema_has_no_secret_columns() {
    let s = Store::open_in_memory().unwrap();
    let tables: Vec<String> = s
        .conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(tables.len() >= 5);
    for t in tables {
        let cols: Vec<String> = s
            .conn
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .unwrap()
            .query_map([&t], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for c in cols {
            assert!(!is_secret_like(&c), "secret-like column {t}.{c}");
        }
    }
}

#[test]
fn newer_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("g.db");
    drop(Store::open(&db).unwrap());
    Connection::open(&db)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    assert!(matches!(
        Store::open(&db),
        Err(StoreError::SchemaTooNew {
            found: 99,
            supported: 4
        })
    ));
}

#[test]
fn unreadable_cache_rows_are_skipped() {
    let s = Store::open_in_memory().unwrap();
    s.replace_lock_cache("r", &[lock("Good.uasset", "u1")], 42)
        .unwrap();
    s.conn
        .execute(
            "INSERT INTO lock_cache VALUES ('r', 'bad', 'id', '../escape', 'u', 'n', NULL, 1, 1)",
            [],
        )
        .unwrap();
    let (locks, at) = s.cached_locks("r").unwrap();
    assert_eq!(at, Some(42));
    assert_eq!(locks.len(), 1);
    assert_eq!(locks[0].path.as_str(), "Good.uasset");
}

#[test]
fn journal_mode_is_exposed() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(&dir.path().join("g.db")).unwrap();
    assert_eq!(s.journal_mode().to_lowercase(), "wal");
}

#[test]
fn journal_prune_removes_only_entries_before_the_cutoff() {
    let s = Store::open_in_memory().unwrap();
    let e = JournalEntry {
        repo: "/r".into(),
        operation: "commit".into(),
        detail: "d".into(),
        outcome: "ok".into(),
    };
    s.journal_append(&e).unwrap();
    s.journal_append(&e).unwrap();
    assert_eq!(s.journal_prune_before(0).unwrap(), 0);
    assert_eq!(s.journal_prune_before(now_secs() + 60).unwrap(), 2);
    assert_eq!(s.journal_prune_before(now_secs() + 60).unwrap(), 0);
}

#[test]
fn journal_prune_older_than_days_keeps_fresh_entries() {
    let s = Store::open_in_memory().unwrap();
    let e = JournalEntry {
        repo: "/r".into(),
        operation: "commit".into(),
        detail: "d".into(),
        outcome: "ok".into(),
    };
    s.journal_append(&e).unwrap();
    assert_eq!(s.journal_prune_older_than_days(90).unwrap(), 0);
}

#[test]
fn remove_recent_deletes_only_that_entry() {
    let s = Store::open_in_memory().unwrap();
    s.touch_recent(Path::new("/a")).unwrap();
    s.touch_recent(Path::new("/b")).unwrap();
    assert!(s.remove_recent(Path::new("/a")).unwrap());
    assert!(!s.remove_recent(Path::new("/missing")).unwrap());
    let left: Vec<PathBuf> = s.recents(10).unwrap().into_iter().map(|r| r.path).collect();
    assert_eq!(left, [PathBuf::from("/b")]);
}
