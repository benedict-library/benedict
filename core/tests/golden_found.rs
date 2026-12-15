//! A golden question is found when its answer is among the first k hits or among the first k catalog rows: an agent
//! reads the catalog rows first, and a skill is chosen there.
mod common;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_CONFIG")
        .env_remove("LIBRARY_EMBED_URL")
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn run(data: &Path, args: &[&str]) -> Value {
    let out = cmd(data).args(args).output().unwrap();
    assert!(out.status.success() || args[0] == "evaluate", "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn an_answer_in_the_first_catalog_rows_is_found() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let wiki = data.join("wiki");
    fs::create_dir_all(wiki.join("entities")).unwrap();
    // A page that says the words many times ranks first among the hits; the skill card says them once.
    for name in ["merge-log", "merge-notes"] {
        let text = format!("# Merge pull request {name}\n\nmerge pull request. merge pull request again. merge pull request today.\n");
        fs::write(wiki.join(format!("entities/{name}.md")), text).unwrap();
    }
    fs::write(wiki.join("c-ship.md"), "---\ntitle: \"Ship a change\"\ndescription: \"Ship a change: merge pull request.\"\n---\n\nSteps for shipping a change to the main branch with review and checks.\n").unwrap();
    let row = json!({"wiki_root":"wiki","central":true,"cards":["c-"]});
    fs::write(data.join("library.json"), json!({"version":1,"libraries":{"main":row}}).to_string()).unwrap();
    run(data, &["index"]);
    let _room = common::Room::start(|| cmd(data));
    fs::write(data.join("golden.jsonl"), "{\"q\":\"merge pull request\",\"answer_doc\":\"c-ship.md\"}\n").unwrap();
    let report = run(data, &["evaluate", "--golden", "golden.jsonl", "--k", "1"]);
    let row = &report["rows"][0];
    assert_ne!(row["rank"], 1, "the card must not lead the hits here: {report}");
    assert_eq!(row["catalog_rank"], 1, "{report}");
    assert_eq!(row["found"], true, "{report}");
    assert_eq!(report["summary"]["hit"], 0, "{report}");
    assert_eq!(report["summary"]["found"], 1, "{report}");
}

