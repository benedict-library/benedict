//! The librarian's pick: saved answers go to a judge command and the chosen ones are filed; a workplace that has gone
//! quiet goes to an agent command once for each stretch of notes.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn benedict(base: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .current_dir(base)
        .env("LIBRARY_CONFIG", base.join("library.json"))
        .env("LIBRARY_DB", base.join("evidence.sqlite"))
        .env("LIBRARY_PICK_SECONDS", "30")
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_ROOM_SOCKET")
        .env_remove("LIBRARY_JUDGE_COMMAND")
        .env_remove("LIBRARY_AGENT_COMMAND");
    command
}

fn last_json(out: &Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_else(|| {
        panic!("no output; stderr: {}", String::from_utf8_lossy(&out.stderr))
    });
    serde_json::from_str(line).unwrap()
}

#[test]
fn the_librarian_files_what_the_judge_chooses_and_judges_each_answer_once() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(benedict(base).args(["init", "--demo"]).output().unwrap().status.success());
    let save = |question: &str| {
        let out = benedict(base).args(["save", question, "A finished answer."]).output().unwrap();
        last_json(&out)["record_id"].clone()
    };
    let wanted = save("Where is the xylo crate?");
    let other = save("A progress note");
    let judge = r#"input=$(cat); echo x >> calls; case "$input" in *xylo*) c=file;; *) c=keep;; esac; printf '{"choice":"%s","p":0.9}\n' "$c""#;
    let run = || {
        let out = benedict(base)
            .env("LIBRARY_JUDGE_COMMAND", judge)
            .args(["librarian", "--iterations", "1"])
            .output()
            .unwrap();
        last_json(&out)
    };
    let row = run();
    let pick = &row["steps"]["pick"]["judge"];
    assert_eq!(pick["filed"], json!([wanted]), "{row}");
    assert_eq!(pick["kept"], json!([other]), "{row}");
    let filed = last_json(&benedict(base).args(["recall", "--id", &wanted.to_string()]).output().unwrap());
    assert!(!filed["filed_at"].as_str().unwrap().is_empty(), "{filed}");
    let row = run();
    assert_eq!(row["steps"]["pick"]["judge"]["filed"], json!([]), "{row}");
    assert_eq!(fs::read_to_string(base.join("calls")).unwrap().lines().count(), 2, "each answer is judged once");
}

#[test]
fn without_a_judge_the_saved_answers_wait() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(benedict(base).args(["init", "--demo"]).output().unwrap().status.success());
    benedict(base).args(["save", "A question", "An answer"]).output().unwrap();
    let row = last_json(&benedict(base).args(["librarian", "--iterations", "1"]).output().unwrap());
    assert_eq!(row["steps"]["pick"]["judge"]["waiting"], json!(1), "{row}");
}

#[test]
fn a_quiet_workplace_goes_to_the_agent_once_for_each_stretch_of_notes() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(benedict(base).args(["init", "--demo"]).output().unwrap().status.success());
    let opened = benedict(base)
        .args(["work", "open", "Why did the build fail?", "Looking at the log."])
        .output()
        .unwrap();
    let work = last_json(&opened)["work_id"].to_string();
    let note = |text: &str| {
        assert!(benedict(base).args(["work", "note", &work, text]).output().unwrap().status.success());
        std::thread::sleep(std::time::Duration::from_millis(30));
    };
    note("The cache was stale.");
    let run = || {
        let out = benedict(base)
            .env("LIBRARY_AGENT_COMMAND", r#"cat > handed.json; echo '{"agent":"tester"}'"#)
            .args(["librarian", "--iterations", "1", "--interval", "0.01"])
            .output()
            .unwrap();
        last_json(&out)
    };
    let row = run();
    assert_eq!(row["steps"]["pick"]["agent"]["handed"].to_string(), format!("[{work}]"), "{row}");
    let handed = fs::read_to_string(base.join("handed.json")).unwrap();
    assert!(handed.contains("The cache was stale.") && handed.contains("benedict save"), "{handed}");
    let row = run();
    assert_eq!(row["steps"]["pick"]["agent"]["handed"], json!([]), "{row}");
    note("It was the lock file.");
    let row = run();
    assert_eq!(row["steps"]["pick"]["agent"]["handed"].to_string(), format!("[{work}]"), "{row}");
}

#[test]
fn a_workplace_that_found_nothing_is_not_handed_over() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(benedict(base).args(["init", "--demo"]).output().unwrap().status.success());
    let open = |question: &str| {
        let out = benedict(base).args(["work", "open", question, "Looking."]).output().unwrap();
        last_json(&out)["work_id"].to_string()
    };
    let (ran, found) = (open("Count the bins"), open("Why did the build fail?"));
    assert!(benedict(base).args(["work", "ran", "--work", &ran, "count the bins", "ls bins", "0", "/runs/1.txt", "4 bins"]).output().unwrap().status.success());
    assert!(benedict(base).args(["work", "note", &found, "The cache was stale."]).output().unwrap().status.success());
    std::thread::sleep(std::time::Duration::from_millis(30));
    let out = benedict(base)
        .env("LIBRARY_AGENT_COMMAND", r#"cat >/dev/null; echo '{"agent":"tester"}'"#)
        .env("LIBRARY_AGENT_LIMIT", "5")
        .args(["librarian", "--iterations", "1", "--interval", "0.01"])
        .output()
        .unwrap();
    let row = last_json(&out);
    assert_eq!(row["steps"]["pick"]["agent"]["handed"].to_string(), format!("[{found}]"), "{row}");
}

#[test]
fn a_pick_round_hands_over_without_the_rest_of_the_cycle() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(benedict(base).args(["init", "--demo"]).output().unwrap().status.success());
    let work = last_json(&benedict(base).args(["work", "open", "Why did the build fail?", "Looking."]).output().unwrap())["work_id"].to_string();
    assert!(benedict(base).args(["work", "note", &work, "The cache was stale."]).output().unwrap().status.success());
    std::thread::sleep(std::time::Duration::from_millis(30));
    let round = |args: &[&str]| {
        benedict(base)
            .env("LIBRARY_AGENT_COMMAND", r#"cat >/dev/null; echo '{"agent":"tester"}'"#)
            .args(["librarian", "--pick-round"])
            .args(args)
            .output()
            .unwrap()
    };
    let row = last_json(&round(&["--interval", "0.01"]));
    assert_eq!(row["pick"]["agent"]["handed"].to_string(), format!("[{work}]"), "{row}");
    assert!(row.get("steps").is_none(), "{row}");
    assert!(!round(&["--iterations", "2"]).status.success());
}

#[test]
fn through_the_courier_the_librarian_asks_once_and_files_on_the_answer() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(benedict(base).args(["init", "--demo"]).output().unwrap().status.success());
    let saved = last_json(&benedict(base).args(["save", "Where is the xylo crate?", "Aisle seven."]).output().unwrap());
    let id = saved["record_id"].to_string();
    let run = || {
        let out = benedict(base)
            .env("LIBRARY_PICK_COURIER", "1")
            .args(["librarian", "--iterations", "1"])
            .output()
            .unwrap();
        last_json(&out)
    };
    let row = run();
    assert_eq!(row["steps"]["pick"]["judge"]["waiting"].to_string(), format!("[{id}]"), "{row}");
    let title = format!("judge record {id}");
    let asked = last_json(&benedict(base).args(["recall", "--question", &title]).output().unwrap());
    let requests: Vec<&Value> = asked["records"].as_array().unwrap().iter().filter(|r| r["source"] == "courier:request").collect();
    assert_eq!(requests.len(), 1, "{asked}");
    assert!(requests[0]["answer"].as_str().unwrap().contains("Aisle seven."), "the request carries the judge's input");
    let request = requests[0]["id"].to_string();
    let row = run();
    assert_eq!(row["steps"]["pick"]["judge"]["waiting"].to_string(), format!("[{id}]"), "{row}");
    let asked = last_json(&benedict(base).args(["recall", "--question", &title]).output().unwrap());
    assert_eq!(asked["records"].as_array().unwrap().len(), 1, "one request while it waits");
    let delivered = benedict(base)
        .args([
            "record", "--room", "librarian", "--question", &title,
            "--query", &format!("courier/request/{request}"),
            "--answer", "External work exit 0\n{\"choice\":\"file\",\"p\":0.8}\n[courier] exit 0 · 0.0s · shown 26 of 26 chars",
            "--source", &format!("courier:result/{request}"),
        ])
        .output()
        .unwrap();
    assert!(delivered.status.success());
    let row = run();
    assert_eq!(row["steps"]["pick"]["judge"]["filed"].to_string(), format!("[{id}]"), "{row}");
}

#[test]
fn a_failed_judgement_is_kept_and_the_next_round_judges_another_answer_first() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    assert!(benedict(base).args(["init", "--demo"]).output().unwrap().status.success());
    let save = |question: &str| {
        let out = benedict(base).args(["save", question, "A finished answer."]).output().unwrap();
        last_json(&out)["record_id"].clone()
    };
    let first = save("First question");
    let second = save("Second question");
    let run = || {
        let out = benedict(base)
            .env("LIBRARY_JUDGE_COMMAND", "exit 3")
            .env("LIBRARY_PICK_LIMIT", "1")
            .args(["librarian", "--iterations", "1"])
            .output()
            .unwrap();
        last_json(&out)["steps"]["pick"]["judge"].clone()
    };
    assert_eq!(run()["failed"][0]["id"], first);
    // The answer that failed waits behind one not yet tried.
    assert_eq!(run()["failed"][0]["id"], second);
    // Each is tried again, up to three times, then left for the operator and named in the round's output.
    for _ in 0..4 {
        run();
    }
    let last = run();
    assert_eq!(last["failed"], json!([]), "{last}");
    assert_eq!(last["given_up"], json!([first, second]), "{last}");
}
