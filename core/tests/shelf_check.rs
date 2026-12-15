//! After an update the room's ping tells how many originals the library's shelf holds (`room ping --shelf check`), so
//! a shelf that is empty, or no longer mounted, shows the moment the library comes back instead of going unnoticed.
mod common;
use serde_json::Value;
use std::{path::Path, process::Command};

fn make(base: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .current_dir(base)
        .env("LIBRARY_CONFIG", base.join("library.json"))
        .env("LIBRARY_DB", base.join("evidence.sqlite"))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_EMBED_URL")
        .env("LIBRARY_ROOM_SOCKET", common::socket(base));
    command
}

fn set_shelf(base: &Path, shelf: Option<&Path>) {
    let path = base.join("library.json");
    let mut reg: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for (_, row) in reg["libraries"].as_object_mut().unwrap() {
        match shelf {
            Some(dir) => row["shelf_root"] = Value::from(dir.to_str().unwrap()),
            None => {
                row.as_object_mut().unwrap().remove("shelf_root");
            }
        }
    }
    std::fs::write(&path, serde_json::to_vec_pretty(&reg).unwrap()).unwrap();
}

fn shelf(base: &Path) -> Value {
    let out = make(base).args(["room", "ping", "--shelf", "check"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let ping: Value = serde_json::from_slice(&out.stdout).unwrap();
    ping["shelf"].clone()
}

#[test]
fn ping_counts_the_originals_on_the_shelf_and_says_when_there_are_none() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(make(base).args(["init", "--demo"]).output().unwrap().status.success());
    let _room = common::Room::start(|| make(base));

    let full = base.join("originals");
    std::fs::create_dir_all(full.join("reports")).unwrap();
    std::fs::write(full.join("reports/a.pdf"), b"%PDF-1.4").unwrap();
    std::fs::write(full.join("notes.md"), b"# notes").unwrap();
    set_shelf(base, Some(&full));
    let seen = shelf(base);
    assert_eq!(seen["originals"], 2, "{seen}");
    assert_eq!(seen["empty"], false, "{seen}");

    let empty = base.join("nothing");
    std::fs::create_dir_all(&empty).unwrap();
    set_shelf(base, Some(&empty));
    let seen = shelf(base);
    assert_eq!(seen["originals"], 0, "{seen}");
    assert_eq!(seen["empty"], true, "{seen}");

    set_shelf(base, Some(&base.join("gone")));
    let seen = shelf(base);
    assert_eq!(seen["empty"], true, "{seen}");
    assert!(seen["error"].is_string(), "a shelf that cannot be opened says why: {seen}");

    set_shelf(base, None);
    let seen = shelf(base);
    assert_eq!(seen["empty"], true, "{seen}");
    assert!(seen["root"].is_null(), "{seen}");

    // Without the option the ping stays as it was: no walk over the shelf on every health check.
    let out = make(base).args(["room", "ping"]).output().unwrap();
    let ping: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(ping.get("shelf").is_none(), "{ping}");
}
