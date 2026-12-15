//! The start of a conversation: the library in one text that is the same, to the letter, until a document changes.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .env("LIBRARY_CONFIG", home.join("library.json"))
        .env("LIBRARY_DB", home.join("records.sqlite"))
        .env_remove("LIBRARY_ROOM_SOCKET")
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_LANG")
        .env_remove("LIBRARY_PROJECT");
    command
}
fn run(home: &Path, args: &[&str]) -> String {
    let out = command(home).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}
/// What the agent's program is told when a conversation starts this way.
fn start(home: &Path, source: &str) -> String {
    let mut child = command(home).arg("hook").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let event = json!({"hook_event_name":"SessionStart","source":source}).to_string();
    child.stdin.take().unwrap().write_all(event.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let told: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    told["hookSpecificOutput"]["additionalContext"].as_str().unwrap_or("").to_owned()
}
fn project(dir: &Path, documents: usize, words: &str) {
    fs::create_dir_all(dir.join("docs")).unwrap();
    for i in 0..documents {
        fs::write(dir.join(format!("docs/{i:04}.md")), format!("# Decision {i}\n{words}\n")).unwrap();
    }
}

#[test]
fn a_small_library_is_there_whole_and_the_same_every_time() {
    let dir = tempdir().unwrap();
    let (home, folder) = (dir.path().join("library"), dir.path().join("river-app"));
    fs::create_dir_all(&home).unwrap();
    project(&folder, 3, "One file is enough. Ask ines@example.com.");
    run(&home, &["init", "--folder", folder.to_str().unwrap()]);
    let first = start(&home, "startup");
    assert_eq!(first.matches("One file is enough.").count(), 3, "{first}");
    assert!(first.contains("shelf:docs/0002.md") && first.contains("benedict search"), "{first}");
    assert!(!first.contains("ines@example.com"), "{first}");
    assert_eq!(start(&home, "startup"), first);
    assert_eq!(start(&home, "clear"), first);
    // A resumed conversation already holds it.
    assert_eq!(start(&home, "resume"), "");
    // After a compaction it is there again, after the line that says what happened.
    assert!(start(&home, "compact").contains("One file is enough."));
    // A changed document changes it.
    fs::write(folder.join("docs/0001.md"), "# Decision 1\nTwo files.\n").unwrap();
    assert!(start(&home, "startup").contains("Two files."));
}

#[test]
fn a_larger_library_is_there_as_the_list_that_fits() {
    let dir = tempdir().unwrap();
    for (documents, wanted) in [(100, "shelf:docs/0099.md — Decision 99"), (900, "0899.md"), (3000, "shelf:docs/ 3000 documents")] {
        let (home, folder) = (dir.path().join(format!("library-{documents}")), dir.path().join(format!("app-{documents}")));
        fs::create_dir_all(&home).unwrap();
        project(&folder, documents, &"Words that fill the page. ".repeat(10));
        run(&home, &["init", "--folder", folder.to_str().unwrap()]);
        let told = start(&home, "startup");
        assert!(told.contains(wanted), "{documents}: {}", told.chars().take(400).collect::<String>());
        // Claude Code turns a longer text into a file nobody is asked to read.
        assert!(told.chars().count() <= 10_000, "{}", told.chars().count());
        assert!(!told.contains("Words that fill"), "{documents}");
    }
    // A program that takes the start from a file can have more of it.
    let all = run(&dir.path().join("library-100"), &["bundle", "--chars", "100000"]);
    assert_eq!(all.matches("# Decision").count(), 100);
}

