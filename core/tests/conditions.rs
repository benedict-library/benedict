//! The conditions of a work record: each one shows the words it comes from, or the question to ask.
use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Output},
};

fn call(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_benedict"))
        .env_clear()
        .env("LIBRARY_CONFIG", home.join("library.json"))
        .env("LIBRARY_DB", home.join("records.sqlite"))
        .args(args)
        .output()
        .unwrap()
}
fn ok(home: &Path, args: &[&str]) -> Value {
    let out = call(home, args);
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}
fn refused(home: &Path, args: &[&str]) -> String {
    let out = call(home, args);
    assert!(!out.status.success(), "{args:?} was accepted");
    String::from_utf8(out.stderr).unwrap()
}
fn names(shown: &Value, list: &str) -> Vec<String> {
    let rows = shown["conditions"][list].as_array().unwrap_or_else(|| panic!("{shown}"));
    rows.iter().map(|r| r["condition"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn a_rule_the_task_never_gave_stays_open_until_it_is_asked() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let id = ok(home, &["work", "open", "Give a 10% coupon and\n free shipping over 50 dollars", "Read the cart code"])["work_id"].to_string();
    let coupon = ok(home, &["work", "condition", &id, "The coupon takes 10% off", "--quote", "10% coupon"]);
    assert_eq!(coupon["source"], "task", "{coupon}");
    // A line break in the task does not hide its words.
    ok(home, &["work", "condition", &id, "Free shipping starts at 50 dollars", "--quote", "coupon and free shipping over 50 dollars"]);

    // The rule an agent would make up: these words are not in the task, so they cannot carry it.
    let rule = "Free shipping counts the price after the coupon";
    let error = refused(home, &["work", "condition", &id, rule, "--quote", "price after the coupon"]);
    assert!(error.contains("not in the task"), "{error}");
    ok(home, &["work", "condition", &id, rule]);
    let shown = ok(home, &["work", "show", &id]);
    assert_eq!(names(&shown, "based").len(), 2);
    assert_eq!(names(&shown, "unbased"), [rule]);
    assert_eq!(shown["conditions"]["open"], 1);

    // Asking it moves it to the questions; it is still open.
    ok(home, &["work", "condition", &id, rule, "--ask", "Does free shipping count the price before or after the coupon?"]);
    let shown = ok(home, &["work", "show", &id]);
    assert_eq!(names(&shown, "unbased"), [] as [String; 0]);
    assert_eq!(shown["conditions"]["to_ask"][0]["words"], "Does free shipping count the price before or after the coupon?");
    assert_eq!(shown["conditions"]["open"], 1);
    // Conditions are not notes.
    assert_eq!(shown["notes"], serde_json::json!([]));
}

#[test]
fn the_operators_answer_carries_the_condition_and_is_not_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    ok(home, &["init", "--demo"]);
    let id = ok(home, &["work", "open", "Add a hook to the long commands", "Find the hook list"])["work_id"].to_string();
    let rule = "A command over 120 seconds needs approval";
    assert!(refused(home, &["work", "condition", &id, rule, "--quote", "over 120 seconds"]).contains("not in the task"));
    let question = "Should a long command need approval, and from how many seconds?";
    let asked = ok(home, &["work", "condition", &id, rule, "--ask", question]);
    assert_eq!(asked["asked_before"], serde_json::json!([]), "{asked}");
    let decision = ok(home, &["save", question, "No approval. Show the expected time only.", "--query", "long command approval"]);
    let record = decision["record_id"].to_string();

    // The answer said no, so the rule goes and the new condition stands on the answer's words.
    ok(home, &["work", "condition", &id, rule, "--drop", "The operator said no approval"]);
    let new = "The hook shows the expected time";
    assert!(refused(home, &["work", "condition", &id, new, "--quote", "Always approve", "--source", &record]).contains(&record));
    // The agent's own note carries nothing.
    let note = ok(home, &["work", "note", &id, "Always approve"])["id"].to_string();
    assert!(refused(home, &["work", "condition", &id, new, "--quote", "Always approve", "--source", &note]).contains("own note"));
    ok(home, &["work", "condition", &id, new, "--quote", "Show the expected time only", "--source", &record]);
    let shown = ok(home, &["work", "show", &id]);
    assert_eq!(names(&shown, "based"), [new]);
    assert_eq!(names(&shown, "dropped"), [rule]);
    assert_eq!(shown["conditions"]["open"], 0);

    // The next task that would ask the same is shown the answer.
    let next = ok(home, &["work", "open", "Add a hook to the backup", "start"])["work_id"].to_string();
    let again = ok(home, &["work", "condition", &next, "Long backups need approval", "--ask", question]);
    assert_eq!(again["asked_before"][0]["id"], decision["record_id"], "{again}");
    assert_eq!(again["asked_before"][0]["answer"], "No approval. Show the expected time only.");
}

#[test]
fn a_page_carries_a_condition_only_with_words_this_work_read() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    ok(home, &["init", "--demo"]);
    let page = "entities/refund.md";
    let text = ok(home, &["read", page])["text"].as_str().unwrap().to_owned();
    let words = text.lines().find(|l| l.len() > 30 && !l.starts_with('#')).unwrap();
    let id = ok(home, &["work", "open", "Write the refund notice", "Check the policy"])["work_id"].to_string();
    let condition = ["work", "condition", &id, "The notice follows the policy", "--quote", words, "--source", page];
    // Read before this work began, perhaps in another version: read it again first.
    let error = refused(home, &condition);
    assert!(error.contains("benedict read"), "{error}");
    ok(home, &["read", page]);
    assert_eq!(ok(home, &condition)["source"], page);
    let error = refused(home, &["work", "condition", &id, "x", "--quote", "words the page does not have", "--source", page]);
    assert!(error.contains(page), "{error}");
    // Another work's number and an unfinished choice are refused.
    assert!(!call(home, &["work", "condition", "999", "x"]).status.success());
    assert!(!call(home, &["work", "condition", &id, "x", "--quote", "refund", "--ask", "which?"]).status.success());
    assert!(!call(home, &["work", "condition", &id, "x", "--source", page]).status.success());
    // A work record without conditions has none open.
    let plain = ok(home, &["work", "open", "Another task", "start"])["work_id"].to_string();
    assert_eq!(ok(home, &["work", "show", &plain])["conditions"]["open"], 0);
}
