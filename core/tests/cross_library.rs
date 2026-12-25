// A question of several words may come as separate arguments, and a record may cite an original of a
// library this one reads, through that library's gate.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
    sync::{Arc, Mutex},
};

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_CONFIG")
        .env("LIBRARY_DB", data.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn out(data: &Path, args: &[&str]) -> Output {
    cmd(data).args(args).output().unwrap()
}

fn run(data: &Path, args: &[&str]) -> Value {
    let o = out(data, args);
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

/// A stand-in gate: answers each request with `reply` and keeps what it was asked.
fn gate(reply: Value) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            kept.lock().unwrap().push(serde_json::from_str::<Value>(&line).unwrap());
            writeln!(&stream, "{reply}").unwrap();
        }
    });
    (address, asked)
}

/// A central library with one page that reads "harbor" through the gate at `address`.
fn central(data: &Path, address: &str) -> String {
    run(data, &["init"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/refund.md"), "# Refund\n\nRefunds within 14 days.\n").unwrap();
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let key = reg["libraries"].as_object().unwrap().keys().next().unwrap().clone();
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":address});
    reg["libraries"][&key]["reads"] = json!(["harbor"]);
    fs::write(&path, reg.to_string()).unwrap();
    run(data, &["index"]);
    key
}

#[test]
fn words_given_apart_are_one_question() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (address, asked) = gate(json!({"library":"harbor","hits":[]}));
    central(data, &address);
    let _room = common::Room::start(|| cmd(data));
    let apart = run(data, &["search", "refunds", "within"]);
    let together = run(data, &["search", "refunds within"]);
    assert_eq!(apart["hits"][0]["path"], "entities/refund.md", "{apart}");
    assert_eq!(apart["hits"], together["hits"]);
    // The library it reads is asked the same question.
    // A passless row first asks the gate for a challenge; this stand-in gives none, so the request goes as it is.
    let asked = asked.lock().unwrap();
    assert_eq!(asked.iter().find(|r| r["cmd"] != "nonce"), Some(&json!({"cmd":"search","args":["--top","3","refunds within"]})));
    // Options may come between the words, and the text form takes them too.
    let text = out(data, &["search", "--text", "refunds", "--top", "2", "within"]);
    assert!(text.status.success(), "{}", String::from_utf8_lossy(&text.stderr));
    assert!(String::from_utf8_lossy(&text.stdout).contains("entities/refund.md"));
    // read still names one page.
    assert!(!out(data, &["read", "entities/refund.md", "entities/other.md"]).status.success());
}

#[test]
fn a_record_cites_an_original_of_a_library_it_reads() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (address, asked) = gate(json!({"library":"harbor","path":"entities/ferry.md","text":"Ferry at dawn.","sha256":"ab"}));
    let key = central(data, &address);
    let _room = common::Room::start(|| cmd(data));
    let saved = run(data, &["save", "When does the ferry leave?", "At dawn.", "--refs", "harbor:entities/ferry.md"]);
    assert_eq!(saved["saved"], true, "{saved}");
    let asked = asked.lock().unwrap();
    assert_eq!(asked.iter().find(|r| r["cmd"] != "nonce"), Some(&json!({"cmd":"read","args":["entities/ferry.md"]})));
    // Its own pages may carry its own key too.
    let own = format!("{key}:entities/refund.md");
    run(data, &["save", "How long for a refund?", "14 days.", "--refs", &own]);
}

#[test]
fn a_cited_original_must_exist_in_a_library_this_one_reads() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (missing, _) = gate(json!({"error":"No such file or directory"}));
    central(data, &missing);
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    reg["libraries"]["bay"] = json!({"name":"Bay library","gate":"127.0.0.1:9"});
    fs::write(&path, reg.to_string()).unwrap();
    let _room = common::Room::start(|| cmd(data));
    let gone = out(data, &["save", "Q?", "A.", "--refs", "harbor:entities/gone.md"]);
    assert!(!gone.status.success());
    assert!(String::from_utf8_lossy(&gone.stderr).contains("harbor"), "{}", String::from_utf8_lossy(&gone.stderr));
    let unread = out(data, &["save", "Q?", "A.", "--refs", "bay:entities/x.md"]);
    assert!(!unread.status.success());
    assert!(String::from_utf8_lossy(&unread.stderr).contains("reads"), "{}", String::from_utf8_lossy(&unread.stderr));
}

