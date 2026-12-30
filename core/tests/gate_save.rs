//! Saving through a gate. Only a caller the owner
//! granted saving may save: a pass issued with `--save`. A being the outside verifier proves saves only when the
//! verifier lets it (tests/gate_may.rs).
//! The record is kept in the library behind the gate, and a central library sends `save --library KEY` there.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    path::Path,
    process::{Child, Command},
};

fn cmd(data: &Path, verifier: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env("LIBRARY_DB", data.join("records.sqlite"))
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_GATE_SIGN_CMD")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data))
        .env("LIBRARY_GATE_VERIFY_CMD", verifier);
    cmd
}

fn run(data: &Path, args: &[&str]) -> Value {
    let out = cmd(data, "").args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

struct Gate(Child);
impl Drop for Gate {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn harbor(data: &Path, verifier: &str) -> (common::Room, Gate, String) {
    fs::create_dir_all(data).unwrap();
    run(data, &["init", "--key", "harbor", "--name", "Harbor library"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/ferry.md"), "# Ferry\n\nThe ferry leaves at dawn.\n").unwrap();
    run(data, &["index"]);
    let room = common::Room::start(|| cmd(data, verifier));
    let (child, address) = common::open_gate(cmd(data, verifier));
    (room, Gate(child), address)
}

fn ask(address: &str, request: Value) -> Value {
    let stream = TcpStream::connect(address).unwrap();
    writeln!(&stream, "{request}").unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

fn save(token: &str, args: &[&str]) -> Value {
    json!({"cmd":"save","args":args,"token":token})
}

#[test]
fn a_pass_without_save_cannot_save_through_the_gate() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data, "");
    let token = run(&data, &["gate", "pass", "add", "reader"])["token"].as_str().unwrap().to_owned();
    let reply = ask(&address, save(&token, &["When does the ferry leave?", "At dawn."]));
    assert!(reply["error"].as_str().unwrap_or("").contains("save"), "{reply}");
    // It still searches.
    let found = ask(&address, json!({"cmd":"search","args":["ferry"],"token":token}));
    assert_eq!(found["hits"][0]["path"], "entities/ferry.md", "{found}");
}

#[test]
fn a_save_pass_keeps_the_record_in_the_library_behind_the_gate() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data, "");
    let issued = run(&data, &["gate", "pass", "add", "writer", "--save"]);
    let token = issued["token"].as_str().unwrap().to_owned();
    assert_eq!(run(&data, &["gate", "pass", "list"])["passes"], json!(["writer"]));
    let reply = ask(&address, save(&token, &["--query", "ferry time", "When does the ferry leave?", "At dawn."]));
    assert_eq!(reply["saved"], true, "{reply}");
    assert_eq!(reply["library"], "harbor", "{reply}");
    let kept = run(&data, &["recall", "--query", "ferry time"]);
    assert!(kept.to_string().contains("At dawn."), "{kept}");
}

#[test]
fn save_through_the_gate_takes_a_question_and_an_answer_only() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data, "");
    let token = run(&data, &["gate", "pass", "add", "writer", "--save"])["token"].as_str().unwrap().to_owned();
    for args in [vec!["only a question"], vec!["--file", "x", "q", "a"], vec!["--session", "s", "q", "a"], vec!["q", "a", "extra"]] {
        let reply = ask(&address, save(&token, &args));
        assert!(reply["error"].is_string(), "{args:?}: {reply}");
    }
}

#[test]
fn a_limited_gate_does_not_save() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data, "");
    let token = run(&data, &["gate", "pass", "add", "writer", "--save"])["token"].as_str().unwrap().to_owned();
    run(&data, &["gate", "pass", "reopen"]);
    let reply = ask(&address, save(&token, &["q", "a"]));
    assert!(reply["error"].is_string(), "{reply}");
}

#[test]
fn a_save_outside_may_is_not_a_grant() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    fs::create_dir_all(&data).unwrap();
    let script = temp.path().join("verifier.sh");
    fs::write(&script, r#"#!/bin/sh
r=$(cat)
case "$r" in
  *'"name":"writer"'*) echo '{"caller":"being:writer","save":true}' ;;
  *) echo '{"caller":"being:reader"}' ;;
esac
"#).unwrap();
    let verifier = format!("sh {}", script.display());
    let (_room, _gate, address) = harbor(&data, &verifier);
    let being = |name: &str| json!({"name":name,"signature":"s","session_signature":"t"});
    for name in ["reader", "writer"] {
        let refused = ask(&address, json!({"being":being(name),"cmd":"save","args":["q","a"]}));
        assert!(refused["error"].as_str().unwrap_or("").contains("did not let it"), "{refused}");
    }
}

#[test]
fn a_central_library_saves_in_a_gate_library_with_its_pass() {
    let temp = tempfile::tempdir().unwrap();
    let far = temp.path().join("harbor");
    let near = temp.path().join("central");
    fs::create_dir_all(&near).unwrap();
    let (_room, _gate, address) = harbor(&far, "");
    let token = run(&far, &["gate", "pass", "add", "central", "--save"])["token"].as_str().unwrap().to_owned();
    run(&near, &["init", "--key", "main", "--name", "Main library"]);
    let path = near.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":address,"token":token});
    reg["libraries"]["main"]["reads"] = json!(["harbor"]);
    fs::write(&path, reg.to_string()).unwrap();
    let saved = run(&near, &["save", "--library", "harbor", "--query", "ferry", "When does the ferry leave?", "At dawn."]);
    assert_eq!(saved["saved"], true, "{saved}");
    assert_eq!(saved["library"], "harbor", "{saved}");
    let kept = run(&far, &["recall", "--query", "ferry"]);
    assert!(kept.to_string().contains("At dawn."), "{kept}");
}

/// A save is kept once: as the record of the library behind the gate, and its own `activity` shows it. The library that
/// sent it keeps no copy, so a program that adds up every library counts one save as one.
#[test]
fn a_save_through_a_gate_is_kept_only_behind_the_gate() {
    let temp = tempfile::tempdir().unwrap();
    let far = temp.path().join("harbor");
    let near = temp.path().join("central");
    fs::create_dir_all(&near).unwrap();
    let (_room, _gate, address) = harbor(&far, "");
    let token = run(&far, &["gate", "pass", "add", "central", "--save"])["token"].as_str().unwrap().to_owned();
    run(&near, &["init", "--key", "main", "--name", "Main library"]);
    let path = near.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":address,"token":token});
    fs::write(&path, reg.to_string()).unwrap();
    let _central = common::Room::start(|| cmd(&near, ""));
    let send = |args: &[&str]| cmd(&near, "").env("LIBRARY_AGENT", "mira").args(args).output().unwrap();
    let out = send(&["save", "--library", "harbor", "--refs", "entities/ferry.md", "When does the ferry leave?", "At dawn."]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(run(&near, &["activity"])["rows"], json!([]));
    let kept = run(&far, &["activity"]);
    let saves: Vec<&Value> = kept["rows"].as_array().unwrap().iter().filter(|r| r["did"] == "save").collect();
    assert_eq!(saves.len(), 1, "{kept}");
    assert_eq!(saves[0]["sources"], json!(["entities/ferry.md"]), "{kept}");
}
