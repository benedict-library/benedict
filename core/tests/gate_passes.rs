//! A gate lets in only a caller that shows a pass the library's owner issued (`benedict gate pass add NAME`).
//! The central library keeps the pass in the gate library's registry row (`"token"`) and reads through the gate.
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

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_ROOM_HOME")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn run(data: &Path, args: &[&str]) -> Value {
    let out = cmd(data).args(args).output().unwrap();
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

/// A harbor library with one page, its room, and its gate on a free loopback port.
fn harbor(data: &Path) -> (common::Room, Gate, String) {
    run(data, &["init", "--key", "harbor", "--name", "Harbor library"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/ferry.md"), "# Ferry\n\nThe ferry leaves at dawn.\n").unwrap();
    run(data, &["index"]);
    let room = common::Room::start(|| cmd(data));
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let address = format!("127.0.0.1:{port}");
    let child = cmd(data).args(["gate", "--listen", &address]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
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

#[test]
fn a_gate_refuses_a_caller_without_a_pass() {
    let temp = tempfile::tempdir().unwrap();
    let (_room, _gate, address) = harbor(temp.path());
    let reply = ask(&address, json!({"cmd":"search","args":["ferry"]}));
    assert!(reply["error"].as_str().unwrap().contains("pass"), "{reply}");
    let reply = ask(&address, json!({"cmd":"search","args":["ferry"],"token":"guessed"}));
    assert!(reply["error"].as_str().unwrap().contains("pass"), "{reply}");
}

#[test]
fn a_pass_lets_a_caller_search_and_read_until_it_is_removed() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (_room, _gate, address) = harbor(data);
    let issued = run(data, &["gate", "pass", "add", "central"]);
    let token = issued["token"].as_str().unwrap().to_owned();
    assert!(token.len() >= 32, "{issued}");
    let found = ask(&address, json!({"cmd":"search","args":["ferry"],"token":token}));
    assert_eq!(found["hits"][0]["path"], "entities/ferry.md", "{found}");
    // The library keeps only a hash of the pass, never the pass itself.
    let kept = fs::read_to_string(data.join("gate-passes")).unwrap();
    assert!(kept.contains("central") && !kept.contains(&token), "{kept}");
    assert_eq!(run(data, &["gate", "pass", "list"])["passes"], json!(["central"]));
    run(data, &["gate", "pass", "remove", "central"]);
    let reply = ask(&address, json!({"cmd":"search","args":["ferry"],"token":token}));
    assert!(reply["error"].as_str().unwrap().contains("pass"), "{reply}");
}

#[test]
fn a_central_library_reads_through_a_gate_with_the_pass_in_its_registry() {
    let temp = tempfile::tempdir().unwrap();
    let far = temp.path().join("harbor");
    let near = temp.path().join("central");
    fs::create_dir_all(&far).unwrap();
    fs::create_dir_all(&near).unwrap();
    let (_room, _gate, address) = harbor(&far);
    let token = run(&far, &["gate", "pass", "add", "central"])["token"].as_str().unwrap().to_owned();
    run(&near, &["init", "--key", "main", "--name", "Main library"]);
    let path = near.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":address,"token":token});
    reg["libraries"]["main"]["reads"] = json!(["harbor"]);
    fs::write(&path, reg.to_string()).unwrap();
    let page = run(&near, &["read", "--library", "harbor", "entities/ferry.md"]);
    assert!(page["text"].as_str().unwrap().contains("dawn"), "{page}");
    // Without the pass the same read is refused.
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":address});
    fs::write(&path, reg.to_string()).unwrap();
    let out = cmd(&near).args(["read", "--library", "harbor", "entities/ferry.md"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("pass"), "{}", String::from_utf8_lossy(&out.stderr));
}

