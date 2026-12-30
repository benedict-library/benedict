//! A save indexes the page it wrote, not the whole library again: it neither reads the shelf nor waits for a
//! full index that is still reading it.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn make(base: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .current_dir(base)
        .env("LIBRARY_CONFIG", base.join("library.json"))
        .env("LIBRARY_DB", base.join("evidence.sqlite"))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_EMBED_URL")
        .env("LIBRARY_ROOM_SOCKET", base.join("room.sock"));
    command
}

fn ok(base: &Path, args: &[&str]) -> Value {
    let out = make(base).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// A library with one page and one shelf original, both indexed.
fn library() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().to_path_buf();
    assert!(make(&base).arg("init").output().unwrap().status.success());
    let shelf = base.join("originals");
    fs::create_dir_all(&shelf).unwrap();
    fs::write(shelf.join("first.md"), "# First original\nquarry").unwrap();
    let path = base.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (_, row) in reg["libraries"].as_object_mut().unwrap() {
        row.as_object_mut().unwrap().remove("shelves");
        row["shelf_root"] = shelf.to_str().unwrap().into();
    }
    fs::write(&path, serde_json::to_vec_pretty(&reg).unwrap()).unwrap();
    fs::write(base.join("wiki/Kept.md"), "# Kept\nharbor").unwrap();
    ok(&base, &["index", "--library", "main"]);
    (tmp, base)
}

/// Pages for one folder import, and the command that approves it.
fn approved(base: &Path, pages: &[(&str, &str)]) -> Vec<String> {
    let from = base.join("incoming");
    let _ = fs::remove_dir_all(&from);
    for (name, text) in pages {
        let page = from.join(name);
        fs::create_dir_all(page.parent().unwrap()).unwrap();
        fs::write(page, text).unwrap();
    }
    let mut args: Vec<String> =
        ["import", "--library", "main", "--to", ".", "--replace", "wiki", from.to_str().unwrap()].map(String::from).to_vec();
    let plan = ok(base, &args.iter().map(String::as_str).collect::<Vec<_>>());
    args.extend(["--approve".into(), plan["confirmation"].as_str().unwrap().into()]);
    args
}

fn import(base: &Path, pages: &[(&str, &str)]) {
    let args = approved(base, pages);
    ok(base, &args.iter().map(String::as_str).collect::<Vec<_>>());
}

#[test]
fn a_save_does_not_read_the_shelf() {
    let (_tmp, base) = library();
    fs::write(base.join("originals/second.md"), "# Second original\nlighthouse").unwrap();
    import(&base, &[("entities/New.md", "# New\nmeadow"), ("Kept.md", "# Kept\nmeadow too")]);
    // The two pages are in the index already; only the new original is left for the full index to find.
    let report = ok(&base, &["index", "--library", "main"]);
    assert_eq!((&report["changed"], &report["removed"], &report["documents"]), (&1.into(), &0.into(), &4.into()), "{report}");
}

#[test]
fn a_save_does_not_wait_for_a_full_index_that_is_reading() {
    let (_tmp, base) = library();
    let args = approved(&base, &[("entities/New.md", "# New\nmeadow")]);
    // A full index holds its lock while it reads the wiki and the shelf. The library was first made without a shelf,
    // so there is a lock of that index too.
    let held: Vec<fs::File> = fs::read_dir(base.join(".library-state"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with("-index.lock"))
        .map(|p| fs::OpenOptions::new().read(true).append(true).open(p).unwrap())
        .collect();
    assert!(!held.is_empty());
    held.iter().for_each(|lock| lock.lock().unwrap());
    let mut child = make(&base).args(&args).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let started = Instant::now();
    let done = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() > Duration::from_secs(20) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let _ = child.kill();
    let _ = child.wait();
    drop(held);
    assert!(done.is_some_and(|s| s.success()), "the import waited for the full index");
    let report = ok(&base, &["index", "--library", "main"]);
    assert_eq!(report["changed"], 0, "the page was indexed by the import: {report}");
}

#[test]
fn a_save_keeps_to_the_named_folders() {
    let (_tmp, base) = library();
    let path = base.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (_, row) in reg["libraries"].as_object_mut().unwrap() {
        row["dirs"] = serde_json::json!(["entities"]);
    }
    fs::write(&path, serde_json::to_vec_pretty(&reg).unwrap()).unwrap();
    let report = ok(&base, &["index", "--library", "main"]);
    assert_eq!((&report["removed"], &report["documents"]), (&1.into(), &1.into()), "{report}");
    import(&base, &[("entities/New.md", "# New\nmeadow")]);
    let report = ok(&base, &["index", "--library", "main"]);
    assert_eq!((&report["changed"], &report["removed"], &report["documents"]), (&0.into(), &0.into(), &2.into()), "{report}");
}

#[test]
fn a_saved_page_stands_for_the_original_with_the_same_text() {
    let (_tmp, base) = library();
    import(&base, &[("First.md", "# First original\nquarry")]);
    let report = ok(&base, &["index", "--library", "main"]);
    assert_eq!((&report["changed"], &report["removed"], &report["documents"]), (&0.into(), &0.into(), &2.into()), "{report}");
}

/// A page another tool writes into the wiki is indexed alone: the shelf, which can be on a slow disk, is not read.
#[test]
fn a_page_seen_in_the_wiki_does_not_read_the_shelf() {
    use std::io::BufRead;
    let (_tmp, base) = library();
    fs::write(base.join("wiki/Old.md"), "# Old\nwillow").unwrap();
    // The first cycle asks the room its questions.
    let mut room = make(&base).args(["room", "serve"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let started = Instant::now();
    while !make(&base).args(["room", "ping"]).output().unwrap().status.success() {
        assert!(started.elapsed() < Duration::from_secs(20), "the room did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut librarian = make(&base)
        .env("LIBRARY_WATCH_SECONDS", "1")
        .args(["librarian", "--library", "main", "--iterations", "2", "--interval", "600"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut rows = std::io::BufReader::new(librarian.stdout.take().unwrap()).lines();
    rows.next().unwrap().unwrap();
    // One page is new, one changed and one is gone, and the shelf has a new original too.
    fs::write(base.join("originals/second.md"), "# Second original\nlighthouse").unwrap();
    fs::write(base.join("wiki/Kept.md"), "# Kept\nmeadow").unwrap();
    fs::remove_file(base.join("wiki/Old.md")).unwrap();
    fs::write(base.join("wiki/New.md"), "# New\nheron").unwrap();
    // The look can come between two of these writes, so the rows are added up.
    let (mut changed, mut removed) = (0, 0);
    let started = Instant::now();
    while (changed, removed) != (2, 1) {
        assert!(started.elapsed() < Duration::from_secs(60), "changed {changed}, removed {removed}");
        let row: Value = serde_json::from_str(&rows.next().unwrap().unwrap()).unwrap();
        let index = &row["steps"]["index"];
        assert_eq!((&row["trigger"], &index["scope"]), (&"watch".into(), &"wiki".into()), "{row}");
        assert!(row["steps"].get("shelf_text").is_none() && row["steps"].get("shelf_family").is_none(), "{row}");
        changed += index["changed"].as_u64().unwrap();
        removed += index["removed"].as_u64().unwrap();
    }
    for child in [&mut librarian, &mut room] {
        let _ = child.kill();
        let _ = child.wait();
    }
    // Only the new original is left for the full index.
    let report = ok(&base, &["index", "--library", "main"]);
    assert_eq!((&report["changed"], &report["removed"]), (&1.into(), &0.into()), "{report}");
}

/// What another program sees of the index: the version, the documents it says it has, the documents it has and how
/// many of the new pages are among them, all of one moment.
fn seen(db: &rusqlite::Connection) -> (String, i64, i64, i64) {
    db.query_row(
        "SELECT s.indexed_at, s.documents, (SELECT count(*) FROM benedict_catalog),
            (SELECT count(*) FROM benedict_catalog WHERE path LIKE 'many/%') FROM benedict_index_state s",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .unwrap()
}

const NEW_PAGES: i64 = 700;

/// A library with many new pages, a full index of them running, and the version before it.
fn indexing() -> (tempfile::TempDir, PathBuf, std::process::Child, rusqlite::Connection, String) {
    let (tmp, base) = library();
    fs::create_dir_all(base.join("wiki/many")).unwrap();
    for n in 0..NEW_PAGES {
        let words: String = (0..60).map(|w| format!(" word{n}x{w}")).collect();
        fs::write(base.join(format!("wiki/many/{n}.md")), format!("# Page {n}\n{words}")).unwrap();
    }
    let db = rusqlite::Connection::open(base.join("evidence.sqlite")).unwrap();
    let before = seen(&db).0;
    let child = make(&base).args(["index", "--library", "main"]).stdout(Stdio::null()).spawn().unwrap();
    (tmp, base, child, db, before)
}

/// Waits until some of the new pages are in the index and not all, and gives what was seen then.
fn part_way(child: &mut std::process::Child, db: &rusqlite::Connection) -> (String, i64, i64, i64) {
    loop {
        let now = seen(db);
        if now.3 > 0 && now.3 < NEW_PAGES {
            return now;
        }
        assert!(child.try_wait().unwrap().is_none() && now.3 == 0, "the pages came all at once: {now:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A search leaves a record, so a search waits while the index is written. A large index is written in parts with
/// rests between them, and is one new version at its end.
#[test]
fn a_large_index_lets_others_write_between_its_parts() {
    let (_tmp, _base, mut child, db, before) = indexing();
    let now = part_way(&mut child, &db);
    assert_eq!((&now.0, now.1), (&before, now.2), "a part is not a version, and its count is right");
    // Others write while pages are still missing.
    db.busy_timeout(Duration::from_secs(20)).unwrap();
    db.execute_batch("BEGIN IMMEDIATE; CREATE TABLE beside (n INTEGER); COMMIT;").unwrap();
    assert!(seen(&db).3 < NEW_PAGES, "the write waited for the whole index");
    assert!(child.wait().unwrap().success());
    let after = seen(&db);
    assert_eq!((after.1, after.2, after.3), (NEW_PAGES + 2, NEW_PAGES + 2, NEW_PAGES));
    assert_ne!(after.0, before);
}

/// The room loads an index when its version changes, so an index that was stopped part-way gets its version from the
/// next one, also when that finds nothing more to write.
#[test]
fn an_index_stopped_part_way_is_a_version_after_the_next() {
    let (_tmp, base, mut child, db, before) = indexing();
    part_way(&mut child, &db);
    child.kill().unwrap();
    child.wait().unwrap();
    let left = seen(&db);
    assert_eq!(left.0, before);
    let mut have: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut paths = db.prepare("SELECT path FROM benedict_catalog").unwrap();
    for path in paths.query_map([], |r| r.get::<_, String>(0)).unwrap() {
        have.insert(path.unwrap());
    }
    for n in 0..NEW_PAGES {
        if !have.contains(&format!("many/{n}.md")) {
            fs::remove_file(base.join(format!("wiki/many/{n}.md"))).unwrap();
        }
    }
    let report = ok(&base, &["index", "--library", "main"]);
    assert_eq!((&report["changed"], &report["removed"]), (&0.into(), &0.into()), "{report}");
    assert_ne!(seen(&db).0, before);
    let again = seen(&db).0;
    ok(&base, &["index", "--library", "main"]);
    assert_eq!(seen(&db).0, again, "nothing changed, so there is no new version");
}

/// Many pages gone at once leave the index in parts too, and a page that is back stays.
#[test]
fn many_removed_pages_leave_in_parts() {
    let (_tmp, base, mut child, db, _) = indexing();
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(base.join("wiki/many")).unwrap();
    let report = ok(&base, &["index", "--library", "main"]);
    assert_eq!((&report["changed"], &report["removed"], &report["documents"]), (&0.into(), &NEW_PAGES.into(), &2.into()), "{report}");
    assert_eq!(seen(&db).2, 2);
}
