use super::*;

fn lock(path: &str, owner: &str) -> Lock {
    Lock {
        path: RepoPath::parse(path).unwrap(),
        owner_oid: owner.into(),
        owner_name: "Ayoub".into(),
        created_at: 100,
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
    assert_eq!(version(&s), 1);
    s.set_setting("k", "v").unwrap();
    drop(s);
    // Reopen: a re-run of `CREATE TABLE` would fail; data must survive.
    let s = Store::open(&db).unwrap();
    assert_eq!(version(&s), 1);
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
            supported: 1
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
            "INSERT INTO lock_cache VALUES ('r', 'bad', '../escape', 'u', 'n', 1)",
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
