//! Handing a work over: one command puts the material and the instruction into a meeting-room task and gives
//! back a short request that names only the task and the commands to read it and to put the answer; the answer is
//! read from the task's reply slot first, and only when that slot is empty from what the worker printed, marked as a
//! fallback so it is counted apart.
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
fn handing_a_work_puts_material_and_instruction_in_the_task_and_the_request_names_only_the_task() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let brief = data.join("brief.md");
    fs::write(&brief, "the secret material line\n").unwrap();

    let handed = json_of(benedict(data, &["task", "hand", "task_garden_261221", brief.to_str().unwrap(), "--ask", "plant what the material says"]).output().unwrap());
    assert_eq!(handed["task"], "task_garden_261221", "{handed}");
    let request = handed["request"].as_str().unwrap_or_else(|| panic!("no request: {handed}"));

    // The material and the instruction are in the task, read back by task and key.
    assert_eq!(passed(benedict(data, &["task", "get", "task_garden_261221", "재료"]).output().unwrap()), "the secret material line\n");
    assert_eq!(passed(benedict(data, &["task", "get", "task_garden_261221", "지시"]).output().unwrap()), "plant what the material says\n");

    // The request carries neither: only the task name and the commands to read and to answer.
    assert!(!request.contains("the secret material line") && !request.contains("plant what the material says"), "{request}");
    assert!(request.contains("benedict task get task_garden_261221 지시"), "{request}");
    assert!(request.contains("benedict task get task_garden_261221 재료"), "{request}");
    assert!(request.contains("benedict task put task_garden_261221 회신"), "{request}");

    // Text mode gives the request alone, ready to hand to another agent.
    let shown = passed(fed(benedict(data, &["task", "hand", "task_garden_261221", "--stdin", "notes.txt", "--ask", "again", "--text"]), "more notes\n"));
    assert!(shown.contains("benedict task put task_garden_261221 회신") && !shown.trim_start().starts_with('{'), "{shown}");

    // A hand without an instruction is refused, not an empty success.
    assert!(!benedict(data, &["task", "hand", "task_garden_261221", brief.to_str().unwrap()]).output().unwrap().status.success());
}

#[test]
fn the_answer_comes_from_the_reply_slot_and_only_an_empty_slot_falls_back_to_what_was_printed() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let printed = data.join("stdout.txt");
    fs::write(&printed, "what the worker printed\n").unwrap();
    passed(fed(benedict(data, &["task", "hand", "task_tree_261221", "--stdin", "brief", "--ask", "count the trees"]), "trees: oak, pine\n"));

    // Nothing in the slot and nothing printed: a failure, not an empty answer.
    assert!(!benedict(data, &["task", "answer", "task_tree_261221"]).output().unwrap().status.success());

    // The slot empty: the printed answer is given back, marked as a fallback.
    let fell = json_of(benedict(data, &["task", "answer", "task_tree_261221", "--fallback", printed.to_str().unwrap()]).output().unwrap());
    assert_eq!((fell["from"].as_str(), fell["answer"].as_str()), (Some("fallback"), Some("what the worker printed\n")), "{fell}");
    let fell_text = benedict(data, &["task", "answer", "task_tree_261221", "--fallback", printed.to_str().unwrap(), "--text"]).output().unwrap();
    assert!(String::from_utf8_lossy(&fell_text.stderr).contains("폴백"), "{fell_text:?}");

    // What was printed may come on standard input, named like task add --stdin, for a caller whose file the
    // library's computer cannot see.
    let piped = json_of(fed(benedict(data, &["task", "answer", "task_tree_261221", "--stdin", "/elsewhere/stdout.txt"]), "printed elsewhere\n"));
    assert_eq!((piped["from"].as_str(), piped["answer"].as_str()), (Some("fallback"), Some("printed elsewhere\n")), "{piped}");

    // The worker put its answer: that wins over what it printed.
    passed(fed(benedict(data, &["task", "put", "task_tree_261221", "회신"]), "two trees"));
    let got = json_of(benedict(data, &["task", "answer", "task_tree_261221", "--fallback", printed.to_str().unwrap()]).output().unwrap());
    assert_eq!((got["from"].as_str(), got["answer"].as_str()), (Some("room"), Some("two trees\n")), "{got}");
    assert_eq!(passed(benedict(data, &["task", "answer", "task_tree_261221", "--text"]).output().unwrap()), "two trees\n");
}
