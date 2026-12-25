//! A library whose folders are reached by another path (moved from a container to the plain install, or a disk mounted
//! elsewhere) keeps its index: only documents whose text changed are written again.
mod common;
use serde_json::Value;
use std::{fs, path::Path, process::Command};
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
fn ok(home: &Path, args: &[&str]) -> Value {
    let out = command(home).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}
fn put(dir: &Path, path: &str, text: &str) {
    let file = dir.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

#[test]
fn a_folder_reached_by_a_new_path_is_not_indexed_again() {
    let dir = tempdir().unwrap();
    let (home, old, new) = (dir.path().join("library"), dir.path().join("mnt-a/river"), dir.path().join("mnt-b/river"));
    fs::create_dir_all(&home).unwrap();
    for i in 0..30 {
        put(&old, &format!("docs/{i}.md"), &format!("# Gauge {i}\nThe water level {i} is read every morning.\n"));
    }
    ok(&home, &["init", "--folder", old.to_str().unwrap()]);
    let first = ok(&home, &["index"]);
    assert_eq!(first["changed"], 0, "{first}");

    fs::create_dir_all(new.parent().unwrap()).unwrap();
    fs::rename(&old, &new).unwrap();
    let config = home.join("library.json");
    let text = fs::read_to_string(&config).unwrap().replace(old.to_str().unwrap(), new.to_str().unwrap());
    fs::write(&config, text).unwrap();
    put(&new, "docs/new.md", "# Alerts\nAlerts go out by mail only.\n");

    let moved = ok(&home, &["index"]);
    assert_eq!((moved["changed"].as_u64(), moved["removed"].as_u64()), (Some(1), Some(0)), "{moved}");
    let _room = common::Room::start(|| command(&home));
    let found = ok(&home, &["search", "alerts by mail"]);
    assert_eq!(found["hits"][0]["path"], "shelf:docs/new.md", "{found}");
}
