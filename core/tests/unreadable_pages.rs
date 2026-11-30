// A wiki can hold pages the library's account may not open (a page saved with owner-only access).
// Indexing skips such a page, says which ones it skipped, and still indexes the rest.
#![cfg(unix)]
mod common;
use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_CONFIG")
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn run(data: &Path, args: &[&str]) -> Value {
    let out = cmd(data).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_page_the_account_may_not_open_is_skipped_and_named() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    run(data, &["init"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/open.md"), "# Open page\n\nThe harbor opens at nine.\n").unwrap();
    let closed = data.join("wiki/entities/closed.md");
    fs::write(&closed, "# Closed page\n\nThe vault opens at noon.\n").unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&closed).is_ok() {
        // An account that ignores file modes (root) cannot show this case.
        return;
    }
    let indexed = run(data, &["index"]);
    assert_eq!(indexed["documents"], 1, "{indexed}");
    assert_eq!(indexed["unreadable"]["count"], 1, "{indexed}");
    assert_eq!(indexed["unreadable"]["first"], serde_json::json!(["entities/closed.md"]), "{indexed}");
    let _room = common::Room::start(|| cmd(data));
    let found = run(data, &["search", "harbor"]);
    assert_eq!(found["hits"][0]["path"], "entities/open.md", "{found}");
    // A wiki with every page readable reports nothing extra.
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o644)).unwrap();
    let again = run(data, &["index"]);
    assert_eq!(again["documents"], 2, "{again}");
    assert!(again.get("unreadable").is_none(), "{again}");
}
