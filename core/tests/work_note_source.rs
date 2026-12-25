//! A work note whose source is a file keeps the head of that file with the judgment, so the next session reads the
//! evidence in the reading room instead of a path on a machine it may not reach.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn benedict(base: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .current_dir(base)
        .env("LIBRARY_CONFIG", base.join("library.json"))
        .env("LIBRARY_DB", base.join("evidence.sqlite"))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_ROOM_SOCKET")
        .env_remove("LIBRARY_SESSION");
    command
}

fn json(out: std::process::Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(text.lines().rev().find(|l| !l.trim().is_empty()).unwrap()).unwrap()
}

#[test]
fn a_file_source_brings_its_head_into_the_work() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(benedict(base).args(["init", "--demo"]).output().unwrap().status.success());
    let opened = json(benedict(base).args(["work", "open", "Why did the build fail?", "Looking at the log."]).output().unwrap());
    let id = opened["work_id"].to_string();
    let log = base.join("build.log");
    let body: String = (1..=400).map(|i| format!("step {i} ok\n")).collect::<String>() + "error: linker not found\n";
    fs::write(&log, &body).unwrap();
    json(benedict(base).args(["work", "note", &id, "The linker is missing.", log.to_str().unwrap()]).output().unwrap());
    json(benedict(base).args(["work", "note", &id, "Plain judgment.", "entities/refund.md"]).output().unwrap());
    let shown = json(benedict(base).args(["work", "show", &id]).output().unwrap());
    let notes = shown["notes"].as_array().unwrap();
    let with_file = notes.iter().find(|n| n["answer"].as_str().unwrap().starts_with("The linker is missing.")).unwrap();
    let answer = with_file["answer"].as_str().unwrap();
    assert!(answer.contains("step 1 ok"), "{answer}");
    // A long file keeps its head and its tail, and says how much it left out.
    assert!(answer.contains("error: linker not found") && answer.contains("lines left out"), "{answer}");
    assert_eq!(with_file["source"], log.to_str().unwrap());
    // A source that is not a file here stays as it was given.
    let plain = notes.iter().find(|n| n["answer"] == "Plain judgment.").unwrap();
    assert_eq!(plain["source"], "entities/refund.md");
}
