//! A library's save rules: a registry row may name patterns (name → regular expression, letter case ignored) that a
//! saved answer must not carry, such as e-mail addresses in a customer's library. `save` refuses an answer that
//! matches and names what it found, so an agent that saves through the engine meets the same rule everywhere.
mod common;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn benedict(data: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .args(args)
        .current_dir(data)
        .env("LIBRARY_PROJECT", "rules")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_DB", data.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    for name in ["LIBRARY_DB_URL", "LIBRARY_DB_URL_FILE", "LIBRARY_ROOM_HOME", "LIBRARY_SESSION", "LIBRARY_LANG", "LIBRARY_TEXT", "LIBRARY_AGENT"] {
        command.env_remove(name);
    }
    command
}

#[test]
fn an_answer_that_carries_what_the_library_refuses_is_not_saved() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    fs::create_dir_all(data.join("farm/entities")).unwrap();
    fs::write(data.join("farm/entities/barn.md"), "# Barn\n").unwrap();
    let rules = json!({"e-mail": "[\\w.+-]+@[\\w-]+\\.[\\w.-]+", "branch": "\\b(?:feat|fix)/[\\w-]+"});
    fs::write(data.join("library.json"), json!({"version":1,"libraries":{"farm":{"wiki_root":"farm","central":true,"save_block":rules}}}).to_string()).unwrap();
    let _room = common::Room::start(|| benedict(data, &[]));

    let out = benedict(data, &["save", "--refs", "entities/barn.md", "Who keeps the barn?", "Write to Keeper@Farm.example and see fix/barn-door"]).output().unwrap();
    assert!(!out.status.success(), "an answer with an address was saved");
    let said = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("e-mail") && said.contains("branch"), "{said}");

    let out = benedict(data, &["save", "--refs", "entities/barn.md", "Who keeps the barn?", "The keeper of the farm"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let kept: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(kept["saved"], true, "{kept}");
}

#[test]
fn a_bare_file_name_is_found_and_a_save_can_be_filed_at_once() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    fs::create_dir_all(data.join("farm/entities")).unwrap();
    fs::write(data.join("farm/entities/barn.md"), "# Barn\n").unwrap();
    fs::write(data.join("library.json"), json!({"version":1,"libraries":{"farm":{"wiki_root":"farm","central":true}}}).to_string()).unwrap();
    let _room = common::Room::start(|| benedict(data, &[]));

    // A file name alone is looked for in queries, entities and concepts, and kept as the path it was found at.
    let out = benedict(data, &["save", "--refs", "barn.md", "Where is the barn?", "Behind the field"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let kept: Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = kept["record_id"].to_string();
    let rec: Value = serde_json::from_slice(&benedict(data, &["recall", "--id", &id]).output().unwrap().stdout).unwrap();
    let source = rec["source"].as_str().or_else(|| rec["records"][0]["source"].as_str()).unwrap_or_default().to_owned();
    assert_eq!(source, "entities/barn.md", "{rec}");
    // A name found nowhere is refused, not dropped in silence.
    assert!(!benedict(data, &["save", "--refs", "nowhere.md", "q", "a"]).output().unwrap().status.success());

    // --file files the answer as a page at once, for a library whose librarian does not pick.
    let out = benedict(data, &["save", "--file", "--refs", "barn.md", "Who paints the barn?", "The keeper paints it red"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let filed: Value = serde_json::from_slice(&out.stdout).unwrap();
    let path = filed["filed"]["path"].as_str().unwrap_or_else(|| panic!("{filed}"));
    assert!(fs::read_to_string(data.join("farm").join(path)).unwrap().contains("The keeper paints it red"));
}
