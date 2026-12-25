//! What a being the outside verifier proves may do at a gate is the verifier's answer (`"may"`): search and read this
//! library always, `"save": true` to keep a question and its answer here, and `"tasks": PREFIX` to work in the
//! meeting-room tasks whose names start with it. Nothing else opens, and the gate keeps nothing about such beings. The
//! operator names further commands that are the verifier's to answer (LIBRARY_GATE_VERIFY_COMMANDS).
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
        .env_remove("LIBRARY_SESSION")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data))
        .env("LIBRARY_GATE_VERIFY_CMD", verifier)
        .env("LIBRARY_GATE_VERIFY_COMMANDS", "greet, search");
    cmd
}

fn run(data: &Path, verifier: &str, args: &[&str]) -> Value {
    let out = cmd(data, verifier).args(args).output().unwrap();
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

/// A library whose gate asks the given verifier about beings.
fn library(data: &Path, verifier: &str) -> (common::Room, Gate, String) {
    fs::create_dir_all(data).unwrap();
    run(data, verifier, &["init", "--key", "harbor", "--name", "Harbor library"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/ferry.md"), "# Ferry\n\nThe ferry leaves at dawn.\n").unwrap();
    run(data, verifier, &["index"]);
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

/// A verifier that proves three beings: skiff may save and work in the tasks named `guest-…`, dinghy gets nothing beside
/// its name (a `"save": true` outside `"may"` is no grant), and raft gets an empty prefix. It answers `greet` itself.
fn verifier_script(dir: &Path) -> String {
    let p = dir.join("verifier.sh");
    fs::write(&p, r#"#!/bin/sh
r=$(cat)
case "$r" in
  *'"cmd":"greet"'*) echo '{"reply":{"hello":"from the verifier"}}' ;;
  *'"name":"skiff"'*) echo '{"caller":"being:skiff","may":{"save":true,"tasks":"guest-"}}' ;;
  *'"name":"dinghy"'*) echo '{"caller":"being:dinghy","save":true}' ;;
  *'"name":"raft"'*) echo '{"caller":"being:raft","may":{"tasks":""}}' ;;
  *) echo '{"error":"unknown being"}' ;;
esac
"#).unwrap();
    format!("sh {}", p.display())
}

fn being(name: &str) -> Value {
    json!({"name":name,"signature":"s","session_signature":"t"})
}

fn by(address: &str, name: &str, cmd: &str, args: Value) -> Value {
    ask(address, json!({"being":being(name),"cmd":cmd,"args":args}))
}

fn refused(reply: &Value) -> bool {
    reply["error"].is_string()
}

#[test]
fn a_proven_being_saves_and_works_only_as_far_as_the_verifier_lets_it() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let verifier = verifier_script(temp.path());
    let (_room, _gate, address) = library(&data, &verifier);

    // Every proven being searches and reads, and sees this library's hits only: no reading-room note, no saved answer.
    run(&data, &verifier, &["work", "open", "When does the ferry leave?", "the harbor asked"]);
    let work = run(&data, &verifier, &["work", "list"]);
    let id = work["works"][0]["id"].as_u64().or_else(|| work["works"][0]["work_id"].as_u64()).unwrap_or(1).to_string();
    run(&data, &verifier, &["work", "note", &id, "the ferry leaves at dawn only on weekdays", "asked the captain"]);
    run(&data, &verifier, &["save", "--query", "ferry", "When does the ferry leave?", "At dawn."]);
    let own = run(&data, &verifier, &["search", "ferry leave dawn"]);
    assert!(own["asked"].as_array().is_some_and(|a| !a.is_empty()), "the library itself sees its saved answers: {own}");
    let seen = by(&address, "dinghy", "search", json!(["ferry leave dawn"]));
    for beside in ["near", "worked", "asked", "side"] {
        assert!(seen.get(beside).is_none(), "{beside} went to a proven being: {seen}");
    }
    for name in ["skiff", "dinghy", "raft"] {
        let found = by(&address, name, "search", json!(["ferry"]));
        assert_eq!(found["hits"][0]["path"], "entities/ferry.md", "{found}");
        assert!(by(&address, name, "read", json!(["entities/ferry.md"])).to_string().contains("dawn"));
    }
    for name in ["dinghy", "raft"] {
        for (cmd, args) in [("save", json!(["q", "a"])), ("task", json!(["put", "guest-ferry", "note", "v"]))] {
            let reply = by(&address, name, cmd, args);
            assert!(reply["error"].as_str().unwrap_or("").contains("did not let it"), "{name} {cmd}: {reply}");
        }
    }

    assert_eq!(by(&address, "skiff", "save", json!(["--query", "ferry", "When?", "At dawn."]))["saved"], true);
    let put = by(&address, "skiff", "task", json!(["put", "guest-ferry", "timetable", "dawn and dusk"]));
    assert!(!refused(&put), "{put}");
    let got = by(&address, "skiff", "task", json!(["get", "guest-ferry", "timetable"]));
    assert!(got.to_string().contains("dawn and dusk"), "{got}");
    // The library sees what the being put, in the same room.
    let seen = run(&data, &verifier, &["task", "list", "guest-ferry"]);
    assert!(seen.to_string().contains("timetable"), "{seen}");

    for (cmd, args) in [
        ("task", json!(["put", "M1", "slot", "v"])),
        ("task", json!(["get", "harbor-plan", "slot"])),
        ("task", json!(["open", "guest-ferry"])),
        ("work", json!(["list"])),
        ("work", json!(["open", "q", "i"])),
        ("families", json!([])),
        ("search", json!(["--library", "harbor", "ferry"])),
        ("read", json!(["--library", "harbor", "entities/ferry.md"])),
        ("save", json!(["--refs", "other:entities/plan.md", "q", "a"])),
    ] {
        let reply = by(&address, "skiff", cmd, args.clone());
        assert!(refused(&reply), "a proven being was let {cmd} {args}: {reply}");
    }
}

#[test]
fn a_command_the_operator_names_is_the_verifiers_and_the_gates_own_stay_the_gates() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let verifier = verifier_script(temp.path());
    let (_room, _gate, address) = library(&data, &verifier);
    assert_eq!(ask(&address, json!({"cmd":"greet"}))["hello"], "from the verifier");
    // `search` is named too, but it is the gate's: without a pass, a key or a being it is refused.
    assert!(refused(&ask(&address, json!({"cmd":"search","args":["ferry"]}))));
    assert!(refused(&ask(&address, json!({"cmd":"farewell"}))));
}
