// What a library already has for the work an agent asks about (#48), and the reading-room work a session can list
// without knowing its ID (#84).
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn benedict(data: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .args(args)
        .current_dir(data)
        .env("LIBRARY_PROJECT", "tools")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    for name in [
        "LIBRARY_DB_URL",
        "LIBRARY_DB_URL_FILE",
        "LIBRARY_DB",
        "LIBRARY_ROOM_HOME",
        "LIBRARY_WEB_CMD",
        "LIBRARY_SIDE_CMD",
        "LIBRARY_SESSION",
        "LIBRARY_EMBED_URL",
        "LIBRARY_LANG",
    ] {
        command.env_remove(name);
    }
    command
}

fn result(out: Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn write(data: &Path, rel: &str, body: &str) {
    let path = data.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn registry(data: &Path, row: Value) {
    write(data, "library.json", &json!({"version":1,"libraries":{"main":row}}).to_string());
}

#[cfg(unix)]
#[test]
fn the_tools_a_library_already_has_for_the_work_come_beside_the_hits() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    registry(data, json!({"wiki_root":"wiki","central":true,"tools":"tools.json"}));
    write(data, "wiki/entities/slides.md", "# Slides\nReading slide decks.\n");
    write(
        data,
        "tools.json",
        &json!([
            {"name":"Document server","does":"turns hwp, hwpx and pptx files into text in about a second",
             "where":"docs.example:8080","words":["pptx","hwp","convert"]},
            {"name":"Mail relay","does":"sends mail","words":["mail"]}
        ])
        .to_string(),
    );
    assert!(benedict(data, &["index"]).output().unwrap().status.success());
    let _room = common::Room::start(|| benedict(data, &[]));
    // The agent asks in its own words; a word of the work the tool does brings it.
    let found = result(benedict(data, &["search", "read PPTX slide decks"]).output().unwrap());
    let tools: Vec<&str> = found["tools"].as_array().unwrap_or_else(|| panic!("{found}")).iter().filter_map(Value::as_str).collect();
    assert_eq!(tools.len(), 1, "{found}");
    assert!(tools[0].starts_with("Document server — turns hwp"), "{tools:?}");
    assert!(tools[0].contains("(docs.example:8080)"), "{tools:?}");
    assert!(found.get("unused").is_none(), "{found}");
    let text = benedict(data, &["search", "--text", "read pptx slides"]).output().unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("## Tools this library already has\nDocument server"), "{text}");
    // A question no tool's words are in shows none.
    assert!(result(benedict(data, &["search", "slides"]).output().unwrap()).get("tools").is_none());
    // A tools choice of the wrong shape is refused.
    registry(data, json!({"wiki_root":"wiki","central":true,"tools":""}));
    assert!(!benedict(data, &["search", "pptx"]).output().unwrap().status.success());
}

#[test]
fn a_session_lists_the_reading_room_work_without_knowing_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("work.sqlite3");
    let call = |project: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_benedict"))
            .env("LIBRARY_DB", &db)
            .env("LIBRARY_PROJECT", project)
            .env_remove("LIBRARY_DB_URL")
            .args(args)
            .output()
            .unwrap()
    };
    // A fresh database is made by its first record, as in records.rs.
    result(call("demo", &["record", "--room", "search", "--query", "start"]));
    let first = result(call("demo", &["work", "open", "Shipment", "Check original"]));
    let second = result(call("demo", &["work", "open", "Prepare notice", "Recover choice"]));
    let listed = result(call("demo", &["work", "list"]));
    let ids: Vec<&Value> = listed["recent_work"].as_array().unwrap_or_else(|| panic!("{listed}")).iter().map(|w| &w["id"]).collect();
    assert_eq!(ids, [&second["work_id"], &first["work_id"]], "{listed}");
    assert_eq!(listed["recent_work"][0]["question"], "Prepare notice");
    // Another project's work is not listed.
    assert_eq!(result(call("other", &["work", "list"]))["recent_work"], json!([]));
}
