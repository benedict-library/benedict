// Versions of one document (final, final2, a copy with a date) name their family's latest version in
// their front matter. A search shows the family once, as that latest version, with the other versions
// it saw listed beside it; every version can still be read.
mod common;
use serde_json::Value;
use std::{fs, path::Path, process::Command};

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

fn version(name: &str, body: &str) -> String {
    format!("---\ntitle: \"{name}\"\nfamily_latest: \"entities/plan_final.md\"\nfamily_size: 3\n---\n\n# {name}\n\n{body}\n")
}

#[test]
fn the_versions_of_one_document_show_once_as_the_latest() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    run(data, &["init"]);
    let wiki = data.join("wiki/entities");
    fs::create_dir_all(&wiki).unwrap();
    // The oldest draft repeats the query words most, so it ranks first on its own.
    fs::write(wiki.join("plan_v1.md"), version("plan v1", "budget plan budget plan budget plan for the harbor festival")).unwrap();
    fs::write(wiki.join("plan_v2.md"), version("plan v2", "budget plan budget plan for the harbor festival, revised")).unwrap();
    fs::write(wiki.join("plan_final.md"), version("plan final", "budget plan for the harbor festival, final")).unwrap();
    // Another document with the same words and no family stays its own hit.
    fs::write(wiki.join("other.md"), "# Other\n\nA budget plan for the river market.\n").unwrap();
    run(data, &["index"]);
    let _room = common::Room::start(|| cmd(data));

    let found = run(data, &["search", "budget plan"]);
    let hits = found["hits"].as_array().unwrap();
    let paths: Vec<&str> = hits.iter().map(|h| h["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["entities/plan_final.md", "entities/other.md"], "{found}");
    assert_eq!(hits[0]["versions"], 3);
    let mut others: Vec<&str> = hits[0]["other_versions"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    others.sort();
    assert_eq!(others, ["entities/plan_v1.md", "entities/plan_v2.md"]);
    assert!(hits[0]["excerpt"].as_str().unwrap().contains("final"));
    assert!(hits[1].get("versions").is_none());

    // An earlier version is still there to read.
    let read = run(data, &["read", "entities/plan_v1.md"]);
    assert!(read["text"].as_str().unwrap().contains("plan v1"));
}
