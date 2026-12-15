//! A project folder becomes the library: its documents are the shelf, found in the first search, and the project itself
//! is only read.
mod common;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .env("LIBRARY_CONFIG", home.join("library.json"))
        .env("LIBRARY_DB", home.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(home))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_PROJECT");
    command
}
fn call(home: &Path, args: &[&str]) -> Output {
    command(home).args(args).output().unwrap()
}
fn ok(home: &Path, args: &[&str]) -> Value {
    let out = call(home, args);
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}
fn put(dir: &Path, path: &str, text: &str) {
    let file = dir.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}
fn paths(found: &Value) -> Vec<&str> {
    found["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap()).collect()
}

#[test]
fn the_first_search_finds_a_past_decision_of_the_project() {
    let dir = tempdir().unwrap();
    let (home, project) = (dir.path().join("library"), dir.path().join("river-app"));
    fs::create_dir_all(&home).unwrap();
    put(&project, "README.md", "# River app\nShows the water level.\n");
    put(&project, "docs/decisions/0001-storage.md", "# Storage\nWe chose SQLite over Redis because one file is enough.\n");
    put(&project, ".gitignore", "node_modules/\nout/\n");
    put(&project, "node_modules/redis/README.md", "# Redis client\nChoose SQLite or Redis.\n");
    put(&project, "out/copy.md", "# Built copy\nSQLite over Redis.\n");
    git(&project, &["init", "-q"]);
    git(&project, &["add", "."]);
    // Not committed yet, and still part of the project.
    put(&project, "docs/새 결정.md", "# 배포\n배포는 금요일에 하지 않는다.\n");
    let before = git(&project, &["status", "--porcelain"]);

    let made = ok(&home, &["init", "--folder", project.to_str().unwrap()]);
    assert_eq!(made["documents"], 3, "{made}");
    let _room = common::Room::start(|| command(&home));
    let found = ok(&home, &["search", "why SQLite over Redis"]);
    assert_eq!(paths(&found)[0], "shelf:docs/decisions/0001-storage.md", "{found}");
    assert!(paths(&found).iter().all(|p| !p.contains("node_modules") && !p.contains("out/")), "{found}");
    let page = ok(&home, &["read", "shelf:docs/decisions/0001-storage.md"]);
    assert!(page["text"].as_str().unwrap().contains("one file is enough"));
    assert_eq!(paths(&ok(&home, &["search", "금요일 배포"]))[0], "shelf:docs/새 결정.md");
    // The library is named after the folder.
    let text = call(&home, &["search", "--text", "SQLite"]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("river-app"));

    // A decision that is written and one that is deleted are followed by the next index.
    put(&project, "docs/decisions/0002-alerts.md", "# Alerts\nAlerts go out by mail only.\n");
    fs::remove_file(project.join("README.md")).unwrap();
    let index = ok(&home, &["index"]);
    assert_eq!((index["changed"].as_u64(), index["removed"].as_u64()), (Some(1), Some(1)), "{index}");
    fs::remove_file(project.join("docs/decisions/0002-alerts.md")).unwrap();
    put(&project, "README.md", "# River app\nShows the water level.\n");
    // What the library keeps never goes into the project.
    ok(&home, &["save", "Who gets alerts?", "The keeper."]);
    assert_eq!(git(&project, &["status", "--porcelain"]), before);
}

#[test]
fn a_decision_deep_in_a_long_document_is_found_at_its_place() {
    let dir = tempdir().unwrap();
    let (home, project) = (dir.path().join("library"), dir.path().join("river-app"));
    fs::create_dir_all(&home).unwrap();
    let filler = |word: &str| (0..60).map(|i| format!("{word} {i} is measured at the gauge every morning.\n")).collect::<String>();
    put(&project, "docs/log.md", &format!("# Log\n{}\nRedis was refused because one file is enough.\n\n{}", filler("Level"), filler("Flow")));
    put(&project, "README.md", "# River app\nRedis and the gauge.\n");
    // The number told to the person counts documents, not the parts they are searched by.
    assert_eq!(ok(&home, &["init", "--folder", project.to_str().unwrap()])["documents"], 2);
    let _room = common::Room::start(|| command(&home));
    let found = ok(&home, &["search", "why was Redis refused"]);
    let place = found["hits"].as_array().unwrap().iter().find(|h| h["original"] == "shelf:docs/log.md").expect("no part of the log");
    let text = ok(&home, &["read", place["path"].as_str().unwrap()]);
    assert!(text["text"].as_str().unwrap().contains("one file is enough"), "{text}");
}

#[test]
fn a_folder_without_git_is_taken_whole_and_the_library_never_holds_itself() {
    let dir = tempdir().unwrap();
    let (home, notes) = (dir.path().join("library"), dir.path().join("notes"));
    fs::create_dir_all(&home).unwrap();
    put(&notes, "a.md", "# One\nfirst\n");
    put(&notes, "deep/b.txt", "second\n");
    let refused = |folder: &Path| {
        let out = call(&home, &["init", "--folder", folder.to_str().unwrap()]);
        assert!(!out.status.success(), "{} was accepted", folder.display());
        assert!(!home.join("library.json").exists());
        String::from_utf8(out.stderr).unwrap()
    };
    assert!(refused(dir.path()).contains("holds the library"));
    assert!(refused(&dir.path().join("missing")).contains("missing"));
    assert!(refused(&notes.join("a.md")).contains("not a folder"));
    assert_eq!(ok(&home, &["init", "--folder", notes.to_str().unwrap(), "--name", "My notes"])["documents"], 2);
}
