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
