//! A record keeps which agent left it: LIBRARY_AGENT on the command line, the pass's name at the gate. `activity`
//! lists who used which sources, without the words of the questions and answers.
mod common;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn command(home: &Path, agent: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .current_dir(home)
        .env_clear()
        .env("PATH", "/no-external-programs")
        .env("LIBRARY_CONFIG", home.join("library.json"))
        .env("LIBRARY_DB", home.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(home));
    if !agent.is_empty() {
        command.env("LIBRARY_AGENT", agent);
    }
    command
}

fn ok(home: &Path, agent: &str, args: &[&str]) -> Value {
    let out = command(home, agent).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_record_keeps_the_agent_and_activity_lists_what_each_one_used() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    ok(home, "", &["init", "--demo"]);
    let _room = common::Room::start(|| command(home, "the room itself"));
    ok(home, "", &["add", "--key", "research"]);
    let question = "When can a fictional product be returned?";
    let found = ok(home, "pickle", &["search", "--question", question, "refund"]);
    ok(home, "pickle", &["read", "entities/refund.md"]);
    let saved = ok(home, "닷", &["save", question, "Within 14 days.", "--refs", "entities/refund.md"]);
    ok(home, "", &["save", "--library", "research", "Another question", "Another answer"]);

    let id = saved["record_id"].to_string();
    assert_eq!(ok(home, "", &["recall", "--id", &id])["agent"], "닷");

    // Every library, oldest first, each row with who, what and which sources.
    let all = ok(home, "", &["activity"]);
    let rows = all["rows"].as_array().unwrap();
    let brief: Vec<Value> = rows.iter().map(|r| json!([r["agent"], r["library"], r["did"]])).collect();
    assert_eq!(
        brief,
        [
            json!(["pickle", "main", "search"]),
            json!(["pickle", "main", "read"]),
            json!(["닷", "main", "save"]),
            json!(["", "research", "save"])
        ]
    );
    assert!(rows[0]["sources"].as_array().unwrap().contains(&json!("entities/refund.md")));
    assert_eq!(rows[1]["sources"], json!(["entities/refund.md"]));
    assert_eq!(rows[2]["sources"], json!(["entities/refund.md"]));
    assert_eq!(rows[3]["sources"], json!([]));
    assert!(rows.iter().all(|r| r["at"].as_str().is_some_and(|at| at.ends_with('Z'))));
    assert_eq!(all["last"], rows[3]["id"]);
    for word in [question, "Within 14 days", "Another"] {
        assert!(!all.to_string().contains(word), "activity shows {word}");
    }

    // A reader continues after the last row it saw.
    let first = found["record_id"].to_string();
    let later = ok(home, "", &["activity", "--after", &first, "--limit", "1"]);
    assert_eq!(later["rows"], json!([rows[1]]));
    assert_eq!(later["last"], rows[1]["id"]);
    let end = all["last"].to_string();
    assert_eq!(ok(home, "", &["activity", "--after", &end]), json!({"rows":[], "last":all["last"]}));
    let one = ok(home, "", &["activity", "--library", "research"]);
    assert_eq!(one["rows"], json!([rows[3]]));

    let long = "x".repeat(65);
    for bad in ["two\nlines", long.as_str()] {
        let out = command(home, bad).args(["read", "entities/refund.md"]).output().unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("LIBRARY_AGENT"));
    }
}

#[test]
fn records_from_before_agents_were_kept_stay_readable() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let old = ok_plain(home, "", &["record", "--room", "search", "--question", "earlier"]);
    rusqlite::Connection::open(home.join("records.sqlite"))
        .unwrap()
        .execute_batch("ALTER TABLE benedict_room_records DROP COLUMN agent")
        .unwrap();
    let id = old["id"].to_string();
    assert_eq!(ok_plain(home, "", &["recall", "--id", &id])["agent"], "");
    ok_plain(home, "dot", &["record", "--room", "search", "--question", "later"]);
    let rows = ok_plain(home, "", &["activity"])["rows"].clone();
    assert_eq!([&rows[0]["agent"], &rows[1]["agent"]], ["", "dot"]);
}

/// Without a room service the command writes the record itself.
fn ok_plain(home: &Path, agent: &str, args: &[&str]) -> Value {
    let out = command(home, agent).env_remove("LIBRARY_ROOM_SOCKET").args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_caller_at_the_gate_is_recorded_under_its_pass() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    ok(home, "", &["init", "--demo"]);
    let address = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let _room = common::Room::start(|| {
        let mut c = command(home, "the room itself");
        c.env("LIBRARY_GATE", &address);
        c
    });
    let pass = ok(home, "", &["gate", "pass", "add", "dot"]);
    let started = Instant::now();
    let mut stream = loop {
        match TcpStream::connect(&address) {
            Ok(s) => break s,
            Err(_) => assert!(started.elapsed() < Duration::from_secs(10), "gate did not open"),
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // A name in the request does not count: the pass says who is asking.
    writeln!(
        stream,
        "{}",
        json!({"cmd":"read","args":["entities/refund.md"],"token":pass["token"],"agent":"pickle"})
    )
    .unwrap();
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).unwrap();
    assert!(serde_json::from_str::<Value>(&reply).unwrap()["text"].is_string(), "{reply}");
    let rows = ok(home, "", &["activity"])["rows"].clone();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!([&rows[0]["agent"], &rows[0]["did"]], ["dot", "read"]);
}

