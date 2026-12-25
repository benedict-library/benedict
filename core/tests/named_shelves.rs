//! A library installed without Docker names several shelves in its registry row (`"shelves": {"laws": DIR, ...}`),
//! each seen at `shelf:<name>/...` as a Docker installation sees its mounts at `/shelf/<name>`.
mod common;
use serde_json::{json, Value};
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

fn set_shelves(base: &Path, shelves: Value) {
    let path = base.join("library.json");
    let mut reg: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for (_, row) in reg["libraries"].as_object_mut().unwrap() {
        row.as_object_mut().unwrap().remove("shelf_root");
        row["shelves"] = shelves.clone();
    }
    std::fs::write(&path, serde_json::to_vec_pretty(&reg).unwrap()).unwrap();
}

#[test]
fn ping_counts_the_originals_of_every_named_shelf() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(make(base).args(["init", "--demo"]).output().unwrap().status.success());

    let laws = base.join("elsewhere/laws");
    let research = base.join("other/research");
    std::fs::create_dir_all(laws.join("20_Governance")).unwrap();
    std::fs::create_dir_all(&research).unwrap();
    std::fs::write(laws.join("20_Governance/a.md"), b"# a").unwrap();
    std::fs::write(research.join("b.pdf"), b"%PDF-1.4").unwrap();
    set_shelves(base, json!({"laws": laws.to_str().unwrap(), "research": research.to_str().unwrap()}));

    let _room = common::Room::start(|| make(base));
    let out = make(base).args(["room", "ping", "--shelf", "check"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let ping: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ping["shelf"]["originals"], 2, "{ping}");
    assert_eq!(ping["shelf"]["empty"], false, "{ping}");

    // An original is read by its shelf's name, as a Docker installation reads /shelf/<name>/...
    let out = make(base).args(["read", "shelf:laws/20_Governance/a.md"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let read: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(read["text"], "# a", "{read}");
    let out = make(base).args(["read", "shelf:nowhere/a.md"]).output().unwrap();
    assert!(!out.status.success(), "a shelf name the library lacks is refused");
}

#[test]
fn shelves_are_added_and_removed_by_name_without_docker() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(make(base).args(["init", "--demo"]).output().unwrap().status.success());
    let laws = base.join("laws");
    std::fs::create_dir_all(&laws).unwrap();
    std::fs::write(laws.join("rule.md"), b"# rule").unwrap();
    let _room = common::Room::start(|| make(base));

    // The example's one unnamed shelf goes before named shelves come, as with install-project.
    let run = |args: &[&str]| make(base).args(args).output().unwrap();
    let out = run(&["shelf", "add", "laws", laws.to_str().unwrap()]);
    let unnamed = String::from_utf8_lossy(&out.stderr).contains("remove it first");
    if !out.status.success() {
        assert!(unnamed, "{}", String::from_utf8_lossy(&out.stderr));
        assert!(run(&["shelf", "remove", "unnamed"]).status.success());
        let out = run(&["shelf", "add", "laws", laws.to_str().unwrap()]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let out = run(&["read", "shelf:laws/rule.md"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!run(&["shelf", "add", "laws", laws.to_str().unwrap()]).status.success(), "one name, one shelf");
    assert!(!run(&["shelf", "add", "bad/name", laws.to_str().unwrap()]).status.success());
    assert!(!run(&["shelf", "add", "gone", base.join("nowhere").to_str().unwrap()]).status.success());

    assert!(run(&["shelf", "remove", "laws"]).status.success());
    let list: Value = serde_json::from_slice(&run(&["shelf", "list"]).stdout).unwrap();
    assert!(list["shelves"].is_null(), "{list}");
    assert!(!run(&["read", "shelf:laws/rule.md"]).status.success());
}
