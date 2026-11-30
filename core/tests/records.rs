use serde_json::Value;
use std::process::{Command, Output};

fn call(db: &std::path::Path, project: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_benedict"))
        .env("LIBRARY_DB", db)
        .env("LIBRARY_PROJECT", project)
        .env_remove("LIBRARY_DB_URL")
        .args(args)
        .output()
        .unwrap()
}

fn value(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn records_kept_under_the_name_before_0_2_0_are_still_recalled() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("library.sqlite3");
    let old = value(call(&db, "central", &["record", "--room", "search", "--question", "이전 기록"]));
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("ALTER TABLE benedict_room_records RENAME TO doseogwan_room_records")
        .unwrap();
    value(call(&db, "central", &["record", "--room", "search", "--question", "새 기록"]));
    let id = old["id"].to_string();
    assert_eq!(value(call(&db, "central", &["recall", "--id", &id])), old);
}

#[test]
fn search_then_filing_remain_distinct_and_scoped_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("library.sqlite3");
    let question = "원래 질문 '3건인가요?'\n다음 사람에게 근거를 남겨줘.";
    let query = "검사표";
    let first = value(call(
        &db,
        "central",
        &[
            "record",
            "--room",
            "search",
            "--question",
            question,
            "--query",
            query,
        ],
    ));
    assert_eq!(first["answer"], "");
    let answer = value(call(
        &db,
        "central",
        &[
            "record",
            "--room",
            "filing",
            "--question",
            question,
            "--query",
            query,
            "--source",
            "shelf/report.txt",
            "--answer",
            "3건",
        ],
    ));
    let history = value(call(&db, "central", &["recall", "--question", question]));
    assert_eq!(history["records"], serde_json::json!([first, answer]));
    let id = first["id"].to_string();
    assert_eq!(value(call(&db, "central", &["recall", "--id", &id])), first);
    for (project, library) in [("unrelated", "main"), ("central", "unrelated")] {
        assert!(
            !call(&db, project, &["recall", "--library", library, "--id", &id])
                .status
                .success()
        );
    }
}

#[test]
fn query_without_original_does_not_claim_to_be_a_user_utterance() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("library.sqlite3");
    let record = value(call(
        &db,
        "project",
        &["record", "--room", "search", "--query", "keyword"],
    ));
    assert_eq!(record["question"], "");
    assert_eq!(
        value(call(&db, "project", &["recall", "--question", "keyword"]))["records"],
        serde_json::json!([])
    );
    assert_eq!(
        value(call(&db, "project", &["recall", "--query", "keyword"]))["records"],
        serde_json::json!([record])
    );
}

#[test]
fn fresh_session_finds_prior_work_and_only_its_reading_notes() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("project.sqlite3");
    value(call(
        &db,
        "demo",
        &["record", "--room", "search", "--query", "start"],
    ));
    let open = value(call(
        &db,
        "demo",
        &["work", "open", "Shipment", "Check original"],
    ));
    let id = open["work_id"].to_string();
    assert_eq!(open["recent_work"], serde_json::json!([]));
    let note = value(call(
        &db,
        "demo",
        &["work", "note", &id, "Use gate B", "shelf:policy.md"],
    ));
    value(call(
        &db,
        "demo",
        &[
            "record",
            "--room",
            "meeting",
            "--query",
            &format!("work/{id}"),
            "--answer",
            "different room",
        ],
    ));
    let next = value(call(
        &db,
        "demo",
        &["work", "open", "Prepare notice", "Recover choice"],
    ));
    assert_eq!(next["recent_work"][0]["id"], open["work_id"]);
    let history = value(call(&db, "demo", &["work", "show", &id]));
    assert_eq!(history["initial"]["answer"], "Check original");
    assert_eq!(history["notes"], serde_json::json!([note]));
    assert!(!call(&db, "other", &["work", "show", &id]).status.success());
    assert!(
        !call(&db, "demo", &["work", "show", &id, "--library", "other"])
            .status
            .success()
    );
}

#[test]
fn reopening_a_task_brings_back_its_earlier_corrections_and_observations() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("project.sqlite3");
    value(call(&db, "demo", &["record", "--room", "search", "--query", "start"]));
    let first = value(call(
        &db,
        "demo",
        &["work", "open", "Order markers for the field survey", "Check the colour decision"],
    ));
    let id = first["work_id"].to_string();
    let correction = value(call(
        &db,
        "demo",
        &["work", "note", &id, "Correction: violet, not orange", "shelf:decision.md"],
    ));
    let observed = value(call(
        &db,
        "demo",
        &["work", "note", &id, "Delegated tab list not visible here; order page unconfirmed"],
    ));
    // Eleven later tasks push the first one out of the recent-work titles.
    for n in 0..11 {
        value(call(&db, "demo", &["work", "open", &format!("Unrelated chore {n}"), "start"]));
    }
    let again = value(call(
        &db,
        "demo",
        &["work", "open", "order markers for the  field survey", "Second attempt"],
    ));
    let earlier = again["earlier_work"].as_array().expect("earlier_work list");
    assert_eq!(earlier.len(), 1, "{again}");
    assert_eq!(earlier[0]["id"], first["work_id"]);
    assert_eq!(earlier[0]["initial"], "Check the colour decision");
    assert_eq!(earlier[0]["same"], true);
    let notes = earlier[0]["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0]["id"], correction["id"]);
    assert_eq!(notes[0]["answer"], "Correction: violet, not orange");
    assert_eq!(notes[0]["source"], "shelf:decision.md");
    assert_eq!(notes[1]["id"], observed["id"]);
    assert!(again["recent_work"].as_array().unwrap().iter().all(|w| w["id"] != first["work_id"]));
    let related = value(call(&db, "demo", &["work", "open", "Survey markers reorder", "x"]));
    assert_eq!(related["earlier_work"][0]["same"], false, "{related}");
}



#[test]
fn the_first_command_on_an_empty_library_can_open_work() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("project.sqlite3");
    let opened = value(call(&db, "demo", &["work", "open", "first task ever", "start"]));
    assert_eq!(opened["work_id"], 1, "{opened}");
    assert!(db.exists());
}
