//! Tasks and mailboxes in the meeting room: material is put into a named task once under a key, and any agent on
//! any machine takes it out by task and key; a mailbox keeps every reply put under a topic, oldest first. Both are
//! room records named `과제 TASK.KEY` and `회신함 TOPIC`, so what was kept before these commands reads the same.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn benedict(data: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .args(args)
        .current_dir(data)
        .env("LIBRARY_PROJECT", "meeting")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_DB", data.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    for name in ["LIBRARY_DB_URL", "LIBRARY_DB_URL_FILE", "LIBRARY_ROOM_HOME", "LIBRARY_SESSION", "LIBRARY_LANG", "LIBRARY_TEXT", "LIBRARY_AGENT"] {
        command.env_remove(name);
    }
    command
}

fn fed(mut command: Command, given: &str) -> Output {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(given.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn passed(out: Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn json_of(out: Output) -> Value {
    let text = passed(out);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn library(data: &Path) {
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/garden.md"), "# Garden\n").unwrap();
    fs::write(data.join("library.json"), json!({"version":1,"libraries":{"central":{"wiki_root":"wiki","central":true}}}).to_string()).unwrap();
}

#[test]
fn material_put_into_a_task_once_is_taken_out_by_task_and_key() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let brief = data.join("brief.md");
    fs::write(&brief, "line one\nline two\nline three\n").unwrap();

    // A file of this machine, named by its key, with a summary; and the same from standard input.
    let added = json_of(benedict(data, &["task", "add", "garden_261211", brief.to_str().unwrap(), "--key", "brief", "--summary", "what to plant"]).output().unwrap());
    assert_eq!((added["task"].as_str(), added["key"].as_str()), (Some("garden_261211"), Some("brief")), "{added}");
    assert!(added["record"].as_i64().is_some(), "{added}");
    let piped = fed(benedict(data, &["task", "add", "garden_261211", "--stdin", "/elsewhere/notes.txt"]), "from another machine\n");
    let piped: Value = serde_json::from_str(&passed(piped)).unwrap();
    assert_eq!(piped["key"], "notes.txt", "a key defaults to the file name: {piped}");

    // Another process takes it out whole or by lines; the latest put of a key wins.
    assert_eq!(passed(benedict(data, &["task", "get", "garden_261211", "brief"]).output().unwrap()), "line one\nline two\nline three\n");
    assert_eq!(passed(benedict(data, &["task", "get", "garden_261211", "brief", "--lines", "2-3"]).output().unwrap()), "line two\nline three\n");
    assert_eq!(passed(benedict(data, &["task", "get", "garden_261211", "notes.txt"]).output().unwrap()), "from another machine\n");

    // A helper puts its answer into a slot from standard input; the list shows every key once, with its summary.
    passed(fed(benedict(data, &["task", "put", "garden_261211", "answer_a"]), "plant basil"));
    passed(fed(benedict(data, &["task", "put", "garden_261211", "answer_a"]), "plant thyme"));
    assert_eq!(passed(benedict(data, &["task", "get", "garden_261211", "answer_a"]).output().unwrap()), "plant thyme\n");
    let listed = json_of(benedict(data, &["task", "list", "garden_261211"]).output().unwrap());
    let keys: Vec<&str> = listed["keys"].as_array().unwrap().iter().map(|k| k["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["brief", "notes.txt", "answer_a"], "{listed}");
    assert_eq!(listed["keys"][0]["summary"], "what to plant");
    let shown = passed(benedict(data, &["task", "list", "garden_261211"]).env("LIBRARY_TEXT", "1").output().unwrap());
    assert!(shown.contains("brief — what to plant"), "{shown}");

    // Material is kept whole: a long file comes back as it went in, with its summary.
    let long: String = (0..3000).map(|i| format!("line {i} of a long transcript\n")).collect();
    let big = data.join("long.txt");
    fs::write(&big, &long).unwrap();
    passed(benedict(data, &["task", "add", "garden_261211", big.to_str().unwrap(), "--key", "long", "--summary", "long one"]).output().unwrap());
    assert_eq!(passed(benedict(data, &["task", "get", "garden_261211", "long"]).output().unwrap()), long);
    let listed = json_of(benedict(data, &["task", "list", "garden_261211"]).output().unwrap());
    assert!(listed["keys"].as_array().unwrap().iter().any(|k| k["key"] == "long" && k["summary"] == "long one"), "{listed}");
    // The list says how long each key is, so a reader knows whether the summary was all of it.
    let long_key = listed["keys"].as_array().unwrap().iter().find(|k| k["key"] == "long").unwrap().clone();
    assert_eq!(long_key["lines"], 3000, "{long_key}");
    let answer = listed["keys"].as_array().unwrap().iter().find(|k| k["key"] == "answer_a").unwrap().clone();
    assert_eq!((answer["lines"].as_u64(), answer["cut"].as_bool()), (Some(1), Some(false)), "{answer}");
    let shown = passed(benedict(data, &["task", "list", "garden_261211"]).env("LIBRARY_TEXT", "1").output().unwrap());
    assert!(shown.contains("long — long one (3000줄 — 다 읽기: task get garden_261211 long)"), "{shown}");
    assert!(shown.contains("answer_a — plant thyme\n") || shown.ends_with("answer_a — plant thyme"), "{shown}");
    // A value longer than the preview is marked as cut.
    let wordy: String = "a long answer without a summary ".repeat(10);
    passed(fed(benedict(data, &["task", "put", "garden_261211", "wordy"]), &wordy));
    let listed = json_of(benedict(data, &["task", "list", "garden_261211"]).output().unwrap());
    let w = listed["keys"].as_array().unwrap().iter().find(|k| k["key"] == "wordy").unwrap().clone();
    assert_eq!(w["cut"], true, "{w}");
    assert!(w["summary"].as_str().unwrap().ends_with('…'), "{w}");

    // What is missing says so, and is not an empty success.
    assert!(!benedict(data, &["task", "get", "garden_261211", "nothing"]).output().unwrap().status.success());
    assert!(!fed(benedict(data, &["task", "put", "garden_261211", "empty"]), "  \n").status.success());

    // A task kept before these commands, as a room record named the old way, reads the same.
    let old = json!({"path":"/old/plan.md","summary":"old plan","text":"kept before"}).to_string();
    passed(benedict(data, &["record", "--room", "meeting", "--question", "과제 garden_261211.plan", "--query", "과제 garden_261211", "--answer", &old]).output().unwrap());
    assert_eq!(passed(benedict(data, &["task", "get", "garden_261211", "plan"]).output().unwrap()), "kept before\n");
}

#[test]
fn a_meeting_room_opened_for_a_work_gets_a_letter_and_number_that_is_its_task() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));

    let opened = json_of(benedict(data, &["task", "open", "공모전 심사"]).output().unwrap());
    let room = opened["room"].as_str().unwrap().to_owned();
    assert!(room.starts_with('M') && room[1..].parse::<i64>().is_ok(), "{opened}");
    assert_eq!(opened["name"], "공모전 심사");

    // The room number is the task: material and answers go in and come out under it, and its list shows the work.
    passed(fed(benedict(data, &["task", "put", &room, "answer"]), "done"));
    assert_eq!(passed(benedict(data, &["task", "get", &room, "answer"]).output().unwrap()), "done\n");
    assert_eq!(passed(benedict(data, &["task", "get", &room, "name"]).output().unwrap()), "공모전 심사\n");
    let listed = json_of(benedict(data, &["task", "list", &room]).output().unwrap());
    assert!(listed["keys"].as_array().unwrap().iter().any(|k| k["key"] == "name" && k["summary"] == "공모전 심사"), "{listed}");

    // Each work gets its own number; the text form names the room the way people call it.
    let other = json_of(benedict(data, &["task", "open", "다른 일"]).output().unwrap());
    assert_ne!(other["room"], opened["room"]);
    let shown = passed(benedict(data, &["task", "open", "세 번째 일"]).env("LIBRARY_TEXT", "1").output().unwrap());
    assert!(shown.starts_with("회의실 M") && shown.contains("세 번째 일"), "{shown}");
    assert!(!benedict(data, &["task", "open", "  "]).output().unwrap().status.success(), "a room needs the name of its work");
}

#[test]
fn a_mailbox_keeps_every_reply_under_its_topic() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));

    passed(fed(benedict(data, &["mail", "put", "garden_261211", "--from", "harbor-agent"]), "first reply"));
    let mut second = benedict(data, &["mail", "put", "garden_261211"]);
    second.env("LIBRARY_AGENT", "ferry-agent");
    passed(fed(second, "second reply"));
    passed(fed(benedict(data, &["mail", "put", "roads_261211", "--from", "laptop-claude"]), "paving done"));
    assert!(!fed(benedict(data, &["mail", "put", "garden_261211"]), "\n").status.success(), "an empty reply is refused");

    let got = json_of(benedict(data, &["mail", "get", "garden_261211"]).output().unwrap());
    let replies = got["replies"].as_array().unwrap();
    let pairs: Vec<(&str, &str)> = replies.iter().map(|r| (r["from"].as_str().unwrap(), r["answer"].as_str().unwrap())).collect();
    assert_eq!(pairs, [("harbor-agent", "first reply"), ("ferry-agent", "second reply")], "{got}");
    let shown = passed(benedict(data, &["mail", "get", "garden_261211"]).env("LIBRARY_TEXT", "1").output().unwrap());
    assert!(shown.contains("[1]") && shown.contains("harbor-agent") && shown.contains("second reply") && shown.contains("-- 2 건"), "{shown}");

    let listed = json_of(benedict(data, &["mail", "list"]).output().unwrap());
    let topics: Vec<(&str, i64)> = listed["topics"].as_array().unwrap().iter().map(|t| (t["topic"].as_str().unwrap(), t["count"].as_i64().unwrap())).collect();
    assert_eq!(topics, [("garden_261211", 2), ("roads_261211", 1)], "{listed}");
}
