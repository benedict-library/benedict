//! The gate's place for an outside verifier: a request that proves a being instead of showing a pass goes to the
//! command the operator names (LIBRARY_GATE_VERIFY_CMD), and a client's signer (LIBRARY_GATE_SIGN_CMD) adds that
//! proof to a request. Here a small script stands in for both; the gate itself checks no signature.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn cmd(data: &Path, verifier: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_ROOM_HOME")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data))
        .env_remove("LIBRARY_GATE_SIGN_CMD")
        .env("LIBRARY_GATE_VERIFY_CMD", verifier);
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

/// A harbor library whose gate asks the given verifier about beings.
fn harbor(data: &Path, verifier: &str) -> (common::Room, Gate, String) {
    run(data, verifier, &["init", "--key", "harbor", "--name", "Harbor library"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/ferry.md"), "# Ferry\n\nThe ferry leaves at dawn.\n").unwrap();
    run(data, verifier, &["index"]);
    let room = common::Room::start(|| cmd(data, verifier));
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let address = format!("127.0.0.1:{port}");
    let child = cmd(data, verifier).args(["gate", "--listen", &address]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let started = Instant::now();
    while TcpStream::connect(&address).is_err() {
        assert!(started.elapsed() < Duration::from_secs(10), "gate never opened");
        std::thread::sleep(Duration::from_millis(20));
    }
    (room, Gate(child), address)
}

fn ask(address: &str, request: Value) -> Value {
    let stream = TcpStream::connect(address).unwrap();
    writeln!(&stream, "{request}").unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}


/// A verifier that knows one being, ferry, and a liar it refuses.
fn verifier_script(dir: &Path) -> String {
    let p = dir.join("verifier.sh");
    fs::write(&p, r#"#!/bin/sh
r=$(cat)
case "$r" in
  *'"cmd":"challenge"'*) echo '{"reply":{"challenge":"c1"}}' ;;
  *'"cmd":"who"'*) echo '{"reply":{"who":"being:ferry"}}' ;;
  *'"name":"liar"'*) echo '{"error":"the signature does not hold"}' ;;
  *'"lease":true'*) echo '{"caller":"being:ferry","lease":{"id":"L1","seconds":900}}' ;;
  *) echo '{"caller":"being:ferry"}' ;;
esac
"#).unwrap();
    format!("sh {}", p.display())
}

#[test]
fn without_a_verifier_the_gate_takes_passes_only() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let (_room, _gate, address) = harbor(&data, "");
    let being = ask(&address, json!({"being":{"name":"ferry","signature":"s","session_signature":"t"},"cmd":"search","args":["ferry"]}));
    assert!(being["error"].as_str().unwrap_or("").contains("passes only"), "{being}");
    let challenge = ask(&address, json!({"cmd":"challenge","being":"ferry"}));
    assert!(challenge["error"].as_str().unwrap_or("").contains("passes only"), "{challenge}");
}

#[test]
fn the_verifier_answers_a_being_and_the_gate_runs_it_as_that_being() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let verifier = verifier_script(temp.path());
    let (_room, _gate, address) = harbor(&data, &verifier);
    assert_eq!(ask(&address, json!({"cmd":"challenge","being":"ferry"}))["challenge"], "c1");
    assert_eq!(ask(&address, json!({"cmd":"who","args":["d"],"lease":{"id":"L1"}}))["who"], "being:ferry");
    let found = ask(&address, json!({"being":{"name":"ferry","signature":"s","session_signature":"t"},"cmd":"search","args":["ferry"]}));
    assert_eq!(found["hits"][0]["path"], "entities/ferry.md", "{found}");
    let visit = ask(&address, json!({"being":{"name":"ferry","signature":"s","session_signature":"t","lease":true},"cmd":"search","args":["ferry"]}));
    assert_eq!(visit["lease"]["id"], "L1", "the verifier's lease goes beside the answer: {visit}");
    let liar = ask(&address, json!({"being":{"name":"liar","signature":"s","session_signature":"t"},"cmd":"search","args":["ferry"]}));
    assert!(liar["error"].as_str().unwrap_or("").contains("does not hold"), "{liar}");
}

#[test]
fn a_clients_signer_proves_the_being_through_another_librarys_gate() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let verifier = verifier_script(temp.path());
    let (_room, _gate, address) = harbor(&data, &verifier);
    let client = temp.path().join("client");
    fs::create_dir_all(&client).unwrap();
    fs::write(client.join("library.json"), json!({"version":1,"libraries":{"harbor":{"name":"Harbor library","gate":address}}}).to_string()).unwrap();
    let signer = temp.path().join("signer.sh");
    fs::write(&signer, "#!/bin/sh\ncat >/dev/null\necho '{\"being\":{\"name\":\"ferry\",\"signature\":\"s\",\"session_signature\":\"t\"}}'\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_benedict"))
        .current_dir(&client)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_ROOM_HOME")
        .env("LIBRARY_DB", client.join("c.sqlite3"))
        .env("LIBRARY_CONFIG", client.join("library.json"))
        .env("LIBRARY_GATE_SIGN_CMD", format!("sh {}", signer.display()))
        .args(["search", "--library", "harbor", "ferry"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("entities/ferry.md"), "a passless client got in as the signer's being: {text} {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn closed_passes_leave_the_verifier_way_open_and_reopened_ones_search_and_read() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let verifier = verifier_script(temp.path());
    let (_room, _gate, address) = harbor(&data, &verifier);
    let token = run(&data, &verifier, &["gate", "pass", "add", "central"])["token"].as_str().unwrap().to_owned();
    run(&data, &verifier, &["gate", "pass", "close"]);
    let closed = ask(&address, json!({"cmd":"search","args":["ferry"],"token":token}));
    assert!(closed["error"].as_str().unwrap_or("").contains("closed"), "{closed}");
    let being = ask(&address, json!({"being":{"name":"ferry","signature":"s","session_signature":"t"},"cmd":"search","args":["ferry"]}));
    assert!(being["hits"].is_array(), "the verifier's way stays open: {being}");
    run(&data, &verifier, &["gate", "pass", "reopen"]);
    let found = ask(&address, json!({"cmd":"search","args":["ferry"],"token":token}));
    assert_eq!(found["hits"][0]["path"], "entities/ferry.md", "{found}");
    let listing = ask(&address, json!({"cmd":"families","args":[],"token":token}));
    assert!(listing["error"].as_str().unwrap_or("").contains("search, read"), "a reopened pass reads only: {listing}");
}
