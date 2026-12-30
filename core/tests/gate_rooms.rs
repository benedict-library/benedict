//! An agent works in the reading room of a library it reaches through that library's gate: the client
//! sends `work … --library KEY` there, and the gate lets a caller the owner granted saving open a work, note on
//! it, show it and list works. A note's source is not read as a file of the library's computer.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    path::Path,
    process::{Child, Command},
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
        .env_remove("LIBRARY_SESSION")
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

fn harbor(data: &Path) -> (common::Room, Gate, String) {
    fs::create_dir_all(data).unwrap();
    run(data, &["init", "--key", "harbor", "--name", "Harbor library"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/ferry.md"), "# Ferry\n\nThe ferry leaves at dawn.\n").unwrap();
    run(data, &["index"]);
    let room = common::Room::start(|| cmd(data));
    let (child, address) = common::open_gate(cmd(data));
    (room, Gate(child), address)
}

/// A member's own computer: its registry names harbor by its gate and the pass it was given.
fn visitor(data: &Path, address: &str, token: &str) {
    fs::create_dir_all(data).unwrap();
    run(data, &["init", "--key", "home", "--name", "Home"]);
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":address,"token":token});
    fs::write(&path, reg.to_string()).unwrap();
}

fn ask(address: &str, request: Value) -> Value {
    let stream = TcpStream::connect(address).unwrap();
    writeln!(&stream, "{request}").unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn a_member_opens_notes_and_shows_a_work_in_the_library_behind_the_gate() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data);
    let token = run(&data, &["gate", "pass", "add", "jtkim", "--save"])["token"].as_str().unwrap().to_owned();
    let home = temp.path().join("home");
    visitor(&home, &address, &token);

    let opened = run(&home, &["work", "open", "When does the ferry leave?", "the owner asked", "--library", "harbor"]);
    let id = opened["work_id"].as_i64().unwrap_or_else(|| panic!("{opened}")).to_string();
    let noted = run(&home, &["work", "note", &id, "At dawn, per the ferry page.", "entities/ferry.md", "--library", "harbor"]);
    assert!(noted.to_string().contains("At dawn"), "{noted}");

    // The work lives in the library behind the gate, under the member's name.
    let shown = run(&data, &["work", "show", &id]);
    let notes = shown["notes"].to_string();
    assert!(notes.contains("At dawn, per the ferry page."), "{shown}");
    assert!(notes.contains("jtkim"), "the note names its member: {shown}");
    let listed = run(&home, &["work", "list", "--library", "harbor"]);
    assert!(listed.to_string().contains("When does the ferry leave?"), "{listed}");
}

fn run_with_input(data: &Path, args: &[&str], input: &str) -> String {
    use std::process::Stdio;
    let mut child = cmd(data).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_member_uses_a_meeting_room_in_the_library_behind_the_gate() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data);
    let token = run(&data, &["gate", "pass", "add", "jtkim", "--save"])["token"].as_str().unwrap().to_owned();
    let home = temp.path().join("home");
    visitor(&home, &address, &token);
    fs::write(home.join("brief.md"), "Ferry brief\nleaves at dawn\n").unwrap();

    let opened = run(&home, &["task", "open", "ferry timetable", "--library", "harbor"]);
    let room = opened["room"].as_str().unwrap_or_else(|| panic!("{opened}")).to_owned();
    run(&home, &["task", "add", &room, "brief.md", "--library", "harbor"]);
    run_with_input(&home, &["task", "put", &room, "answer", "--library", "harbor"], "At dawn\nand at noon\n");

    // The room is kept in the library behind the gate, its value whole across lines.
    assert_eq!(run_with_input(&data, &["task", "get", &room, "answer"], ""), "At dawn\nand at noon\n");
    assert_eq!(run_with_input(&home, &["task", "get", &room, "brief.md", "--library", "harbor"], ""), "Ferry brief\nleaves at dawn\n");
    let listed = run(&home, &["task", "list", &room, "--library", "harbor"]);
    assert!(listed.to_string().contains("answer"), "{listed}");
}

#[test]
fn a_member_hands_a_work_and_takes_its_answer_through_the_gate() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data);
    let token = run(&data, &["gate", "pass", "add", "jtkim", "--save"])["token"].as_str().unwrap().to_owned();
    let home = temp.path().join("home");
    visitor(&home, &address, &token);
    fs::write(home.join("brief.md"), "Ferry brief\n").unwrap();
    fs::write(home.join("printed.txt"), "printed only\n").unwrap();

    let handed = run(&home, &["task", "hand", "task_ferry", "brief.md", "--ask", "time the ferry", "--library", "harbor"]);
    assert!(handed["request"].as_str().unwrap_or("").contains("benedict task put task_ferry 회신 --library harbor"), "{handed}");
    assert_eq!(run_with_input(&data, &["task", "get", "task_ferry", "재료"], ""), "Ferry brief\n");
    assert_eq!(run_with_input(&data, &["task", "get", "task_ferry", "지시"], ""), "time the ferry\n");

    // An empty reply slot behind the gate falls back; a put answer wins.
    let fell = run(&home, &["task", "answer", "task_ferry", "--fallback", "printed.txt", "--library", "harbor"]);
    assert_eq!(fell["from"], "fallback", "{fell}");
    run_with_input(&home, &["task", "put", "task_ferry", "회신", "--library", "harbor"], "at dawn\n");
    let got = run(&home, &["task", "answer", "task_ferry", "--fallback", "printed.txt", "--library", "harbor"]);
    assert_eq!((got["from"].as_str(), got["answer"].as_str()), (Some("room"), Some("at dawn\n")), "{got}");
}

#[test]
fn the_gate_refuses_a_meeting_room_that_reads_files_here_or_a_caller_without_saving() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data);
    let writer = run(&data, &["gate", "pass", "add", "jtkim", "--save"])["token"].as_str().unwrap().to_owned();
    let reader = run(&data, &["gate", "pass", "add", "reader"])["token"].as_str().unwrap().to_owned();
    let reply = ask(&address, json!({"cmd":"task","args":["open","x"],"token":reader}));
    assert!(reply["error"].as_str().unwrap_or("").contains("save"), "{reply}");
    for args in [
        json!(["add", "M1", "/etc/passwd"]),
        json!(["add", "M1", "--stdin", "k"]),
        json!(["put", "M1", "slot"]),
        json!(["get", "M1", "k", "--library", "other"]),
        json!(["open", "two\nlines"]),
    ] {
        let reply = ask(&address, json!({"cmd":"task","args":args,"token":writer}));
        assert!(reply["error"].is_string(), "{args}: {reply}");
    }
}

#[test]
fn a_note_through_the_gate_does_not_read_a_file_of_the_library_computer() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data);
    fs::write(data.join("secret.txt"), "the-secret-line\n").unwrap();
    let token = run(&data, &["gate", "pass", "add", "jtkim", "--save"])["token"].as_str().unwrap().to_owned();
    let opened = ask(&address, json!({"cmd":"work","args":["open","q","i"],"token":token}));
    let id = opened["work_id"].to_string();
    let secret = data.join("secret.txt").to_string_lossy().into_owned();
    let noted = ask(&address, json!({"cmd":"work","args":["note",id,"look",secret],"token":token}));
    assert!(noted["error"].is_null(), "{noted}");
    let shown = run(&data, &["work", "show", &id]);
    assert!(!shown.to_string().contains("the-secret-line"), "{shown}");
}

#[test]
fn a_caller_without_saving_does_not_work_here() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data);
    let token = run(&data, &["gate", "pass", "add", "reader"])["token"].as_str().unwrap().to_owned();
    let reply = ask(&address, json!({"cmd":"work","args":["open","q","i"],"token":token}));
    assert!(reply["error"].as_str().unwrap_or("").contains("save"), "{reply}");
}

#[test]
fn the_gate_refuses_work_that_reaches_files_or_other_libraries() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("harbor");
    let (_room, _gate, address) = harbor(&data);
    let token = run(&data, &["gate", "pass", "add", "jtkim", "--save"])["token"].as_str().unwrap().to_owned();
    for args in [
        json!(["ran", "why", "cmd", "0", "/etc/passwd", "shown"]),
        json!(["condition", "1", "c", "--source", "/etc/passwd"]),
        json!(["open", "q", "i", "--library", "other"]),
        json!(["open", "q", "i", "--session", "s"]),
        json!(["note", "not-a-number", "j"]),
        json!(["show"]),
        json!(["list", "extra"]),
    ] {
        let reply = ask(&address, json!({"cmd":"work","args":args,"token":token}));
        assert!(reply["error"].is_string(), "{args}: {reply}");
    }
}

/// A relay in front of a library on another computer gives no challenge, so nothing it gets says who asks: the request
/// names the agent, and the record there can name it.
#[test]
fn a_gate_without_a_challenge_is_told_who_asks() {
    let dir = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (told, asked) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let reply = if request["cmd"] == "nonce" { json!({"error":"no such command"}) } else { json!({"recent_work":[]}) };
            writeln!(&stream, "{reply}").unwrap();
            told.send(request).unwrap();
        }
    });
    let home = dir.path().join("home");
    visitor(&home, &address, "none");
    let path = home.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":address});
    fs::write(&path, reg.to_string()).unwrap();
    let out = cmd(&home).env("LIBRARY_AGENT", "mate").args(["work", "list", "--library", "harbor"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let request = asked.iter().find(|r| r["cmd"] == "work").unwrap();
    assert_eq!(request["agent"], "mate", "{request}");
    assert!(request.get("signed").is_none(), "{request}");
}
