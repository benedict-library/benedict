//! The hook command: what an agent's program is told around a request, and that it never stops the agent.
mod common;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .env_clear()
        .env("PATH", "/no-external-programs")
        .env("LIBRARY_CONFIG", home.join("library.json"))
        .env("LIBRARY_DB", home.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(home));
    command
}
fn ok(home: &Path, args: &[&str]) -> Value {
    let out: Output = command(home).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}
/// Run the hook with this standard input; it always ends with 0, because 2 would stop the agent's request.
fn hook(mut command: Command, input: &str) -> String {
    let mut child = command
        .arg("hook")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}
/// The text the agent's program adds to the conversation.
fn context(stdout: &str, event: &str) -> String {
    let value: Value = serde_json::from_str(stdout).unwrap();
    assert_eq!(value["hookSpecificOutput"]["hookEventName"], event);
    value["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_owned()
}
fn prompt(text: &str) -> String {
    json!({"hook_event_name":"UserPromptSubmit","session_id":"s1","prompt":text}).to_string()
}

#[test]
fn a_request_arrives_with_the_earlier_answer_and_the_pages_that_share_its_words() {
    let home = tempdir().unwrap();
    let home = home.path();
    ok(home, &["init", "--demo"]);
    let _room = common::Room::start(|| command(home));
    let question = "When can a fictional product be returned?";
    ok(home, &["save", question, "Within 14 days. Ask ines@example.com.", "--query", "refund", "--refs", "entities/refund.md"]);
    let before = ok(home, &["activity"])["last"].clone();

    let same = context(&hook(command(home), &prompt(question)), "UserPromptSubmit");
    assert!(same.contains("same question"), "{same}");
    assert!(same.contains("Within 14 days."), "{same}");
    assert!(same.contains("entities/refund.md"), "{same}");
    assert!(same.contains("benedict read"), "{same}");
    // Personal data is masked as in a search.
    assert!(!same.contains("ines@example.com"), "{same}");

    let near = context(&hook(command(home), &prompt("How long may a fictional product wait for a refund?")), "UserPromptSubmit");
    assert!(near.contains("Within 14 days.") && !near.contains("same question"), "{near}");

    // The hook's own look is not an agent using the library.
    assert_eq!(ok(home, &["activity"])["last"], before);
}

#[test]
fn a_decision_arrives_as_its_sentence_with_the_place_it_stands() {
    let dir = tempdir().unwrap();
    let (home, project) = (dir.path().join("library"), dir.path().join("river-app"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(project.join("docs")).unwrap();
    let decision = "We chose SQLite over Redis because one file is enough. Ask ines@example.com.";
    std::fs::write(project.join("docs/storage.md"), format!("# Storage\n\nHow the water levels are kept.\n\n{decision}\n")).unwrap();
    std::fs::write(project.join("README.md"), "# River app\nShows the water level.\n").unwrap();
    ok(&home, &["init", "--folder", project.to_str().unwrap()]);
    let _room = common::Room::start(|| command(&home));

    let text = context(&hook(command(&home), &prompt("why did we take SQLite over Redis?")), "UserPromptSubmit");
    let page = text.find("- shelf:docs/storage.md").expect(&text);
    let line = text.find("5: We chose SQLite over Redis because one file is enough.").expect(&text);
    assert!(page < line, "{text}");
    assert!(!text.contains("ines@example.com"), "{text}");
}

#[test]
fn after_a_compaction_the_agent_is_told_where_earlier_work_is() {
    let home = tempdir().unwrap();
    let home = home.path();
    ok(home, &["init", "--demo"]);
    let compact = json!({"hook_event_name":"SessionStart","source":"compact"}).to_string();
    let text = context(&hook(command(home), &compact), "SessionStart");
    assert!(text.contains("benedict search"), "{text}");
    // A conversation that is taken up again already holds what it was told at its start.
    let resumed = json!({"hook_event_name":"SessionStart","source":"resume"}).to_string();
    assert_eq!(hook(command(home), &resumed), "");
}

#[test]
fn a_hook_never_stops_the_request() {
    let home = tempdir().unwrap();
    let home = home.path();
    ok(home, &["init", "--demo"]);
    // Without the room nothing can be searched: the agent is told, instead of believing nothing is there.
    let text = context(&hook(command(home), &prompt("When can a product be returned?")), "UserPromptSubmit");
    assert!(text.contains("benedict room serve"), "{text}");
    // A request without words, an event the library has nothing for, and input that is no JSON add nothing.
    assert_eq!(hook(command(home), &prompt("?!")), "");
    assert_eq!(hook(command(home), r#"{"hook_event_name":"Stop"}"#), "");
    assert_eq!(hook(command(home), "not json"), "");
    // No library on this machine.
    let mut bare = Command::new(env!("CARGO_BIN_EXE_benedict"));
    bare.env_clear().current_dir(home.parent().unwrap());
    assert_eq!(hook(bare, &prompt("When can a product be returned?")), "");
}

/// The plugin's hooks start a script that is in the repository, and the script finds the library the one-line
/// installer set up even when the program that opened the agent never read the profile.
#[cfg(unix)]
#[test]
fn the_plugin_script_finds_the_installed_library() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let hooks: Value = serde_json::from_str(&std::fs::read_to_string(root.join("hooks/hooks.json")).unwrap()).unwrap();
    for event in ["UserPromptSubmit", "SessionStart"] {
        let command = hooks["hooks"][event][0]["hooks"][0]["command"].as_str().unwrap();
        assert_eq!(command, r#"sh "${CLAUDE_PLUGIN_ROOT}/hooks/library.sh""#);
    }
    assert_eq!(hooks["hooks"]["SessionStart"][0]["matcher"], "startup|clear|compact");

    let home = tempdir().unwrap();
    let home = home.path();
    ok(home, &["init", "--demo"]);
    let settings = home.join(".config/benedict");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(settings.join("env"), format!("export LIBRARY_CONFIG=\"{}/library.json\"\n", home.display())).unwrap();
    let programs = Path::new(env!("CARGO_BIN_EXE_benedict")).parent().unwrap();
    let mut script = Command::new("/bin/sh");
    script.env_clear().env("HOME", home).env("PATH", format!("{}:/usr/bin:/bin", programs.display()));
    script.arg(root.join("hooks/library.sh"));
    let compact = json!({"hook_event_name":"SessionStart","source":"compact"}).to_string();
    assert!(context(&hook(script, &compact), "SessionStart").contains("benedict search"));
}
