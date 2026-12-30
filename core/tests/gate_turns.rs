//! A gate that is asked by many at once lets each wait its turn: it runs a few commands at a time, and the others are
//! answered after them, not refused.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    path::Path,
    process::Command,
};

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env("LIBRARY_DB", data.join("records.sqlite"))
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_GATE_SIGN_CMD")
        .env_remove("LIBRARY_GATE_VERIFY_CMD")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn ask(address: &str, request: Value) -> Value {
    let stream = TcpStream::connect(address).unwrap();
    let _ = writeln!(&stream, "{request}");
    let mut line = String::new();
    match BufReader::new(&stream).read_line(&mut line) {
        Ok(_) => serde_json::from_str(&line).unwrap_or_else(|_| json!({"error": "no answer"})),
        Err(e) => json!({"error": e.to_string()}),
    }
}

#[cfg(unix)]
#[test]
fn a_search_slower_than_those_before_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let run = |args: &[&str]| -> Value {
        let out = cmd(data).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    run(&["init", "--key", "harbor", "--name", "Harbor library"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/ferry.md"), "# Ferry\n\nThe ferry leaves at dawn.\n").unwrap();
    run(&["index"]);
    let token = run(&["gate", "pass", "add", "reader"])["token"].as_str().unwrap().to_owned();
    let _room = common::Room::start(|| cmd(data));
    let delay = data.join("delay");
    fs::write(&delay, "0").unwrap();
    let mut gate = cmd(data);
    gate.env("LIBRARY_SIDE_CMD", format!("sleep $(cat {}) #", delay.display())).env("LIBRARY_SIDE_TIMEOUT", "60");
    let (mut gate, address) = common::open_gate(gate);
    let search = || ask(&address, json!({"cmd":"search","args":["ferry"],"token":token}));
    for _ in 0..12 {
        assert_eq!(search()["hits"][0]["path"], "entities/ferry.md");
    }
    // The computer is busy now: the same search takes many times longer.
    fs::write(&delay, "4").unwrap();
    let slow = search();
    let _ = gate.kill();
    let _ = gate.wait();
    assert_eq!(slow["hits"][0]["path"], "entities/ferry.md", "{slow}");
}

#[cfg(unix)]
#[test]
fn twenty_that_come_together_are_all_answered() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let run = |args: &[&str]| -> Value {
        let out = cmd(data).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    run(&["init", "--key", "harbor", "--name", "Harbor library"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/ferry.md"), "# Ferry\n\nThe ferry leaves at dawn.\n").unwrap();
    run(&["index"]);
    let pass = run(&["gate", "pass", "add", "reader"]);
    let token = pass["token"].as_str().unwrap().to_owned();
    let _room = common::Room::start(|| cmd(data));
    // Each search takes a second beside its hits, so the first ones are still running when the last comes.
    let mut slow = cmd(data);
    slow.env("LIBRARY_SIDE_CMD", "sleep 1 #");
    let (mut gate, address) = common::open_gate(slow);
    let answers: Vec<Value> = std::thread::scope(|s| {
        let asked: Vec<_> = (0..20)
            .map(|_| s.spawn(|| ask(&address, json!({"cmd":"search","args":["ferry"],"token":token}))))
            .collect();
        asked.into_iter().map(|a| a.join().unwrap()).collect()
    });
    let _ = gate.kill();
    let _ = gate.wait();
    let refused: Vec<&Value> = answers.iter().filter(|a| a["hits"][0]["path"] != "entities/ferry.md").collect();
    assert!(refused.is_empty(), "{} of 20 were not answered: {}", refused.len(), refused[0]);
}
