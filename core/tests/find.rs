//! Finding words across the documents that searches bring: the second step, after the search that chose them.
mod common;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .env("LIBRARY_CONFIG", home.join("library.json"))
        .env("LIBRARY_DB", home.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(home))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_PROJECT");
    command
}
fn call(home: &Path, args: &[&str]) -> Output {
    command(home).args(args).output().unwrap()
}
fn ok(home: &Path, args: &[&str]) -> Value {
    let out = call(home, args);
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}
fn places(found: &Value) -> Vec<(&str, u64)> {
    found["lines"].as_array().unwrap().iter().map(|l| (l["path"].as_str().unwrap(), l["line"].as_u64().unwrap())).collect()
}

#[test]
fn words_are_found_across_every_document_the_questions_bring() {
    let dir = tempdir().unwrap();
    let (home, project) = (dir.path().join("library"), dir.path().join("river-app"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(project.join("docs")).unwrap();
    for i in 0..12 {
        fs::write(project.join(format!("docs/gauge-{i:02}.md")), format!("# Gauge {i}\nGauge station.\nThe limit is {i} m.\n")).unwrap();
    }
    fs::write(project.join("docs/mail.md"), "# Mail\nAlerts go out by mail.\nThe limit of mails is 5. Ask ines@example.com.\n").unwrap();
    fs::write(project.join("docs/other.md"), "# Other\nThe limit of nothing.\n").unwrap();
    ok(&home, &["init", "--folder", project.to_str().unwrap()]);
    let _room = common::Room::start(|| command(&home));

    // Every gauge document is brought by the question, more than a search shows; the others are not looked into.
    let found = ok(&home, &["find", "LIMIT is (7|11)", "--in", "gauge station"]);
    assert_eq!(places(&found), [("shelf:docs/gauge-07.md", 3), ("shelf:docs/gauge-11.md", 3)], "{found}");
    assert_eq!(found["documents"], 12, "{found}");
    // A second question adds its documents. Personal data is masked as in a search.
    let both = ok(&home, &["find", "limit of", "--in", "gauge station", "--in", "alerts by mail"]);
    assert_eq!((places(&both), &both["documents"]), (vec![("shelf:docs/mail.md", 3)], &13.into()), "{both}");
    assert!(!both.to_string().contains("ines@example.com"), "{both}");
    // It is kept as a use of the library, like a search.
    assert!(ok(&home, &["activity"]).to_string().contains("gauge-07"));

    let refused = |args: &[&str]| {
        let out = call(&home, args);
        assert!(!out.status.success(), "{args:?} was accepted");
        String::from_utf8(out.stderr).unwrap()
    };
    assert!(refused(&["find", "limit"]).contains("--in"));
    assert!(refused(&["find", "(", "--in", "gauge"]).contains("pattern"));
}

