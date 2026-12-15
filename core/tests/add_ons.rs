//! An add-on program extends Benedict without living in it: `benedict NAME …` runs `benedict-NAME` from beside the
//! program or the PATH, and a gate lets passes run the first words its operator names (LIBRARY_GATE_COMMANDS,
//! `NAME=WORD,WORD`), also while the gate is limited. A client sends any of them to another library's gate with
//! `benedict gate send KEY NAME …`.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// An add-on that answers with who ran it and with what.
fn add_on(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let program = bin.join("benedict-hello");
    fs::write(&program, "#!/bin/sh\nprintf '{\"hello\":\"%s\",\"args\":\"%s\"}\\n' \"$LIBRARY_AGENT\" \"$*\"\n").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn with_path(bin: &Path) -> String {
    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default())
}

fn cmd(data: &Path, bin: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_GATE_VERIFY_CMD")
        .env_remove("LIBRARY_GATE_SIGN_CMD")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data))
        .env("LIBRARY_GATE_COMMANDS", "hello=list,show")
        .env("PATH", with_path(bin));
    cmd
}

fn run(data: &Path, bin: &Path, args: &[&str]) -> Value {
    let out = cmd(data, bin).args(args).output().unwrap();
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

fn ask(address: &str, request: Value) -> Value {
    let stream = TcpStream::connect(address).unwrap();
    writeln!(&stream, "{request}").unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn an_add_on_runs_as_a_benedict_command() {
    let temp = tempfile::tempdir().unwrap();
    let bin = add_on(temp.path());
    let said = run(temp.path(), &bin, &["hello", "list", "x"]);
    assert_eq!(said["args"], "list x", "{said}");
    let none = cmd(temp.path(), &bin).args(["nothing-here"]).output().unwrap();
    assert!(!none.status.success());
    assert!(String::from_utf8_lossy(&none.stderr).contains("unknown command"), "an unknown command without an add-on still says so");
}

#[test]
fn a_gate_runs_the_words_its_operator_adds_and_a_client_sends_them() {
    let temp = tempfile::tempdir().unwrap();
    let bin = add_on(temp.path());
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    run(&data, &bin, &["init", "--key", "harbor", "--name", "Harbor library"]);
    let _room = common::Room::start(|| cmd(&data, &bin));
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let address = format!("127.0.0.1:{port}");
    let _gate = Gate(cmd(&data, &bin).args(["gate", "--listen", &address]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let started = Instant::now();
    while TcpStream::connect(&address).is_err() {
        assert!(started.elapsed() < Duration::from_secs(10), "gate never opened");
        std::thread::sleep(Duration::from_millis(20));
    }
    let token = run(&data, &bin, &["gate", "pass", "add", "visitor"])["token"].as_str().unwrap().to_owned();

    let listed = ask(&address, json!({"token":token,"cmd":"hello","args":["list"]}));
    assert_eq!(listed["args"], "list", "{listed}");
    assert!(listed["hello"].as_str().unwrap_or("").contains("visitor"), "the add-on runs as the pass: {listed}");
    let other = ask(&address, json!({"token":token,"cmd":"hello","args":["post"]}));
    assert!(other["error"].as_str().unwrap_or("").contains("list, show"), "{other}");
    let unknown = ask(&address, json!({"token":token,"cmd":"nothing","args":["x"]}));
    assert!(unknown["error"].as_str().unwrap_or("").contains("cmd must"), "{unknown}");
    run(&data, &bin, &["gate", "pass", "close"]);
    run(&data, &bin, &["gate", "pass", "reopen"]);
    let limited = ask(&address, json!({"token":token,"cmd":"hello","args":["show"]}));
    assert_eq!(limited["args"], "show", "a limited gate still runs what its operator added: {limited}");

    let client = temp.path().join("client");
    fs::create_dir_all(&client).unwrap();
    fs::write(client.join("library.json"), json!({"version":1,"libraries":{"harbor":{"name":"Harbor library","gate":address,"token":token}}}).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_benedict"))
        .current_dir(&client)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_GATE_SIGN_CMD")
        .env("LIBRARY_DB", client.join("c.sqlite3"))
        .env("LIBRARY_CONFIG", client.join("library.json"))
        .args(["gate", "send", "harbor", "hello", "show", "J1"])
        .output()
        .unwrap();
    let sent: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(sent["args"], "show J1", "{sent}");
}
