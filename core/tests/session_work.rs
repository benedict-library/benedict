//! A session's work: the first search or read a session makes opens a reading-room work record, and what the
//! session reads piles into it. The next session then finds what was read and judged, without the agent keeping a
//! list by hand. A read also shows only the lines asked for, and takes a file outside the library on standard input.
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
        .env("LIBRARY_PROJECT", "session")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_DB", data.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    for name in [
        "LIBRARY_DB_URL",
        "LIBRARY_DB_URL_FILE",
        "LIBRARY_ROOM_HOME",
        "LIBRARY_WEB_CMD",
        "LIBRARY_SIDE_CMD",
        "LIBRARY_SESSION",
        "LIBRARY_EMBED_URL",
        "LIBRARY_LANG",
        "LIBRARY_TEXT",
        "LIBRARY_AGENT",
    ] {
        command.env_remove(name);
    }
    command
}

fn result(out: Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

fn ok(data: &Path, args: &[&str]) -> Value {
    result(benedict(data, args).output().unwrap())
}

fn text(data: &Path, args: &[&str]) -> String {
    let out = benedict(data, args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn refused(data: &Path, args: &[&str]) -> String {
    let out = benedict(data, args).output().unwrap();
    assert!(!out.status.success(), "{args:?} was accepted");
    String::from_utf8(out.stderr).unwrap()
}

/// The command's result with `given` on its standard input.
fn fed(mut command: Command, given: &str) -> Output {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // A command that refuses before it reads its input closes the pipe first; its refusal is the answer looked at.
    if let Err(e) = child.stdin.take().unwrap().write_all(given.as_bytes()) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
    }
    child.wait_with_output().unwrap()
}

const GARDEN: &str = "# Garden\nGarden policy.\n\n## Beds\nRaised beds hold herbs.\n| bed | herb |\n";

/// A central library named central, so a command that names no library shows which one it chose.
fn library(data: &Path) {
    let write = |rel: &str, body: &str| {
        let path = data.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    };
    write("library.json", &json!({"version":1,"libraries":{"central":{"wiki_root":"wiki","central":true},"side":{"wiki_root":"side"}}}).to_string());
    write("side/entities/pond.md", "# Pond\nNewts.\n");
    write("wiki/entities/garden.md", GARDEN);
    write("wiki/entities/roads.md", "# Roads\nPaving.\n");
    ok(data, &["index"]);
}

fn notes(data: &Path, id: i64) -> Vec<(String, String)> {
    let shown = ok(data, &["work", "show", &id.to_string()]);
    let rows = shown["notes"].as_array().unwrap_or_else(|| panic!("{shown}"));
    rows.iter().map(|n| (n["answer"].as_str().unwrap().to_owned(), n["source"].as_str().unwrap().to_owned())).collect()
}

#[cfg(unix)]
#[test]
fn a_sessions_first_search_opens_its_work_and_what_it_reads_piles_there() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));

    let first = ok(data, &["search", "--session", "s1", "garden"]);
    let id = first["work"]["id"].as_i64().unwrap_or_else(|| panic!("{first}"));
    assert_eq!(first["work"]["opened"], true, "{first}");
    // The work is kept in the library the search chose, under the session, with the words it asked.
    let shown = ok(data, &["work", "show", &id.to_string()]);
    assert_eq!(shown["initial"]["library"], "central", "{shown}");
    assert_eq!(shown["initial"]["session"], "s1");
    assert_eq!(shown["initial"]["question"], "garden");

    // A read of the same session piles into it, and a later search is noted on it.
    let page = ok(data, &["read", "--session", "s1", "entities/garden.md"]);
    assert_eq!(page["work"], json!({"id":id,"opened":false}), "{page}");
    let again = ok(data, &["search", "--session", "s1", "paving"]);
    assert_eq!(again["work"], json!({"id":id,"opened":false}), "{again}");
    let kept = notes(data, id);
    assert!(kept.iter().any(|(_, source)| source == "entities/garden.md"), "{kept:?}");
    assert!(kept.iter().any(|(answer, _)| answer.contains("paving")), "{kept:?}");

    // Another session has its own work; a search without a session opens none.
    let other = ok(data, &["search", "--session", "s2", "garden"]);
    assert_ne!(other["work"]["id"], id);
    assert_eq!(other["work"]["opened"], true);
    assert!(ok(data, &["search", "garden"]).get("work").is_none());
    assert!(ok(data, &["read", "entities/garden.md"]).get("work").is_none());

    // The work a session opens itself is where it reads from then on; LIBRARY_SESSION names the session too.
    let mine = result(benedict(data, &["work", "open", "Plan the garden", "start"]).env("LIBRARY_SESSION", "s1").output().unwrap());
    let mine = mine["work_id"].as_i64().unwrap();
    let page = result(benedict(data, &["read", "entities/roads.md"]).env("LIBRARY_SESSION", "s1").output().unwrap());
    assert_eq!(page["work"]["id"], mine, "{page}");
    assert!(notes(data, mine).iter().any(|(_, source)| source == "entities/roads.md"));

    // A page of another library is noted on the same work, which stays in the central library.
    let page = result(benedict(data, &["read", "--library", "side", "entities/pond.md"]).env("LIBRARY_SESSION", "s1").output().unwrap());
    assert_eq!(page["work"]["id"], mine, "{page}");
    assert!(notes(data, mine).iter().any(|(answer, _)| answer == "read entities/pond.md (library side)"));

    // --work names the work of a read whatever the session.
    let page = ok(data, &["read", "--work", &id.to_string(), "entities/roads.md"]);
    assert_eq!(page["work"]["id"], id, "{page}");
    assert!(refused(data, &["read", "--work", "999999", "entities/roads.md"]).contains("work"));

    // The text output names the work and how to note a judgment on it.
    let shown = text(data, &["search", "--text", "--session", "s1", "garden"]);
    assert!(shown.contains(&format!("## Work — {mine}")) && shown.contains(&format!("benedict work note {mine}")), "{shown}");
    let shown = text(data, &["read", "--text", "--session", "s1", "entities/garden.md"]);
    assert!(shown.lines().next().unwrap().ends_with(&format!("work {mine}")), "{shown}");
}

#[cfg(unix)]
#[test]
fn a_read_shows_the_lines_asked_for() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let body = |shown: String| shown.lines().skip(1).map(str::to_owned).collect::<Vec<_>>();
    let head = text(data, &["read", "--lines", "2-4", "entities/garden.md"]);
    assert!(head.starts_with("## entities/garden.md (central) sha256 ") && head.lines().next().unwrap().contains("6 lines"), "{head}");
    assert_eq!(body(head), ["2: Garden policy.", "3: ", "4: ## Beds"]);
    // The lines that hold one of the words, each with the line before and after it.
    assert_eq!(body(text(data, &["read", "--q", "herbs nothing", "entities/garden.md"])), ["4: ## Beds", "5: Raised beds hold herbs.", "6: | bed | herb |"]);
    assert_eq!(body(text(data, &["read", "--q", "absent", "entities/garden.md"])), ["(no line holds these words)"]);
    // The contents: where each heading starts and how much stands under it.
    assert_eq!(
        body(text(data, &["read", "--toc", "entities/garden.md"])),
        ["1: # Garden — 3 lines · 22 chars · 0 table lines", "4: ## Beds — 3 lines · 44 chars · 1 table lines"]
    );
    // Without them --text prints the whole page as before, and the result stays JSON.
    assert_eq!(body(text(data, &["read", "--text", "entities/garden.md"])).join("\n") + "\n", GARDEN);
    assert_eq!(ok(data, &["read", "entities/garden.md"])["text"], GARDEN);
}

#[cfg(unix)]
#[test]
fn a_file_outside_the_library_is_read_from_standard_input() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let id = ok(data, &["work", "open", "Fix the cart", "Read the cart code"])["work_id"].as_i64().unwrap();
    let work = id.to_string();
    let read = result(fed(benedict(data, &["read", "--stdin", "--work", &work, "/home/a/cart.rs"]), "fn total() {}\n// free over 50\n"));
    assert_eq!(read["path"], "/home/a/cart.rs", "{read}");
    assert_eq!(read["outside"], true);
    assert_eq!(read["text"], "fn total() {}\n// free over 50\n");
    assert!(read["record_id"].as_i64().is_some());
    assert!(notes(data, id).iter().any(|(_, source)| source == "/home/a/cart.rs"));
    // The words it read carry a condition of the work, as a page's do.
    ok(data, &["work", "condition", &work, "Shipping is free over 50", "--quote", "free over 50", "--source", "/home/a/cart.rs"]);
    // A page of the library is never given on standard input: its path would vouch for words the library does not hold.
    let out = fed(benedict(data, &["read", "--stdin", "entities/garden.md"]), "made up");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("absolute"), "{}", String::from_utf8_lossy(&out.stderr));
    // Nothing on standard input is refused: an empty read would be kept as if the file had been read (0 lines, the hash
    // of nothing), and a pipe that failed upstream would pass unnoticed.
    let empty = fed(benedict(data, &["read", "--stdin", "/home/a/coding-principles.md"]), "");
    assert!(!empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stderr).contains("nothing on standard input"), "{}", String::from_utf8_lossy(&empty.stderr));
    // Lines are chosen in it as in a page.
    let shown = fed(benedict(data, &["read", "--stdin", "--lines", "2", "/home/a/cart.rs"]), "fn total() {}\n// free over 50\n");
    assert_eq!(String::from_utf8(shown.stdout).unwrap().lines().nth(1), Some("2: // free over 50"));
}

#[cfg(unix)]
#[test]
fn a_record_command_that_names_no_library_means_the_central_one_and_text_can_be_the_default() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let opened = ok(data, &["work", "open", "Plan the garden", "start"]);
    assert_eq!(opened["initial"]["library"], "central", "{opened}");
    assert_eq!(ok(data, &["record", "--room", "meeting", "--question", "q", "--answer", "a"])["library"], "central");
    assert_eq!(ok(data, &["recall", "--question", "q"])["records"][0]["answer"], "a");
    fed(benedict(data, &["var", "put", "plan"]), "beds");
    assert_eq!(ok(data, &["var", "get", "plan"]), "beds");
    assert_eq!(ok(data, &["work", "list"])["recent_work"][0]["question"], "Plan the garden");
    // Without a registry the records stay in main, as before.
    let bare = tempfile::tempdir().unwrap();
    let alone = Command::new(env!("CARGO_BIN_EXE_benedict"))
        .env_clear()
        .env("LIBRARY_CONFIG", bare.path().join("library.json"))
        .env("LIBRARY_DB", bare.path().join("records.sqlite"))
        .args(["work", "open", "q", "start"])
        .output()
        .unwrap();
    assert_eq!(result(alone)["initial"]["library"], "main");

    // LIBRARY_TEXT=1 makes text the output of search and read; --json asks for JSON again.
    let shown = benedict(data, &["read", "entities/roads.md"]).env("LIBRARY_TEXT", "1").output().unwrap();
    assert!(String::from_utf8(shown.stdout).unwrap().starts_with("## entities/roads.md (central)"));
    let shown = benedict(data, &["read", "--json", "entities/roads.md"]).env("LIBRARY_TEXT", "1").output().unwrap();
    assert_eq!(result(shown)["path"], "entities/roads.md");
}

/// What the courier ran is kept on the session's work: the reason, the command, how it ended, the head of what it
/// showed and the file that holds the whole output — so the next session reads the results and not only the judgments.
#[cfg(unix)]
#[test]
fn a_run_the_courier_hands_over_is_kept_on_the_sessions_work() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let id = ok(data, &["search", "--session", "s1", "garden"])["work"]["id"].as_i64().unwrap();
    let ran = ok(data, &["work", "ran", "--session", "s1", "count the beds", "wc -l beds.txt", "0", "/runs/1.txt", "12 beds.txt\n"]);
    assert_eq!(ran["work"], json!({"id":id,"opened":false}), "{ran}");
    let kept = notes(data, id);
    let (answer, _) = kept.iter().find(|(_, source)| source == "/runs/1.txt").unwrap_or_else(|| panic!("{kept:?}"));
    for part in ["wc -l beds.txt", "exit 0", "count the beds", "12 beds.txt"] {
        assert!(answer.contains(part), "{part} missing: {answer}");
    }

    // A session without a work gets one under the reason; a run without a session or a work keeps nothing.
    let other = ok(data, &["work", "ran", "--session", "s3", "build the shed", "make", "2", "/runs/2.txt", ""]);
    assert_eq!(other["work"]["opened"], true, "{other}");
    let shown = ok(data, &["work", "show", &other["work"]["id"].to_string()]);
    assert_eq!(shown["initial"]["question"], "build the shed", "{shown}");
    assert!(ok(data, &["work", "ran", "x", "true", "0", "/runs/3.txt", ""])["work"].is_null());

    // --work names the work whatever the session.
    let work = id.to_string();
    let named = ok(data, &["work", "ran", "--work", &work, "--session", "s3", "again", "true", "0", "/runs/4.txt", ""]);
    assert_eq!(named["work"]["id"], id, "{named}");

    // A long output keeps only its head on the work; the file holds the rest.
    ok(data, &["work", "ran", "--work", &work, "long", "seq", "0", "/runs/5.txt", &"x".repeat(5000)]);
    let (answer, _) = notes(data, id).into_iter().find(|(_, source)| source == "/runs/5.txt").unwrap();
    assert!(answer.chars().count() < 2000 && answer.contains("in the file"), "{} chars", answer.chars().count());
}

/// Before the librarian files anything, a search finds what other sessions noted on their work — the judgments and the
/// runs, not the searches and reads that piled there by themselves, and not the asking session's own notes — so the
/// next session goes on from them (benedict O3).
#[cfg(unix)]
#[test]
fn a_search_finds_what_other_sessions_noted_on_their_work() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let id = ok(data, &["work", "open", "--session", "s1", "Plan the compost", "start"])["work_id"].as_i64().unwrap();
    let work = id.to_string();
    ok(data, &["work", "note", &work, "Compost beds need turning twice a month", "notes/compost.md"]);
    ok(data, &["work", "ran", "--work", &work, "count the compost bins", "ls bins", "0", "/runs/9.txt", "4 bins\n"]);
    ok(data, &["read", "--work", &work, "entities/garden.md"]);

    let found = ok(data, &["search", "--session", "s2", "compost turning"]);
    let rows = found["worked"].as_array().unwrap_or_else(|| panic!("{found}"));
    let note = rows.iter().find(|r| r["answer"].as_str().unwrap_or("").contains("twice a month")).unwrap_or_else(|| panic!("{found}"));
    assert_eq!((note["work"].as_i64(), note["question"].as_str()), (Some(id), Some("Plan the compost")), "{note}");
    assert!(rows.iter().all(|r| !r["answer"].as_str().unwrap_or("").starts_with("read ")), "{found}");
    let found = ok(data, &["search", "--session", "s2", "compost bins"]);
    assert!(found["worked"].as_array().unwrap().iter().any(|r| r["answer"].as_str().unwrap().contains("ls bins")), "{found}");

    // The asking session's own notes are not shown back to it.
    let mine = ok(data, &["search", "--session", "s1", "compost turning"]);
    assert!(mine["worked"].as_array().is_none_or(|r| r.is_empty()), "{mine}");

    // The text output names them apart from the ranked hits.
    let shown = text(data, &["search", "--text", "--session", "s3", "compost turning"]);
    assert!(shown.contains("## Work notes not yet filed") && shown.contains("twice a month"), "{shown}");
}

/// What a session found stays findable until it is filed, however many notes came after it.
#[cfg(unix)]
#[test]
fn a_search_finds_a_judgment_older_than_the_latest_notes() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let work = ok(data, &["work", "open", "--session", "s1", "Phone line", "start"])["work_id"].to_string();
    ok(data, &["work", "note", &work, "The spare line answers with the violet key", "notes/line.md"]);
    // 근거: the search used to look at the latest 3,000 notes only; one more than that hid every earlier note.
    let db = rusqlite::Connection::open(data.join("records.sqlite")).unwrap();
    db.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<3001)
        INSERT INTO benedict_room_records (project, library, room, question, query, answer, source, at, kind)
        SELECT project, library, room, question, query, 'read entities/garden.md', 'entities/garden.md', at, kind
        FROM benedict_room_records, n WHERE query='work/' || ?1 AND answer LIKE 'The spare line%'",
        [&work],
    )
    .unwrap();
    let found = ok(data, &["search", "--session", "s2", "violet key"]);
    let rows = found["worked"].as_array().unwrap_or_else(|| panic!("{found}"));
    assert!(rows.iter().any(|r| r["answer"].as_str().unwrap_or("").contains("violet key")), "{found}");
}

/// A session that opens another session's work to read it is kept: activity shows which session opened which work,
/// and a note or a read on a named work keeps the session that wrote it, so the share of works a later session went on
/// from is counted from the library's records alone.
#[cfg(unix)]
#[test]
fn a_session_that_opens_a_work_is_kept_in_activity_with_its_session() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data);
    let _room = common::Room::start(|| benedict(data, &[]));
    let id = ok(data, &["work", "open", "--session", "s1", "Plan the compost", "start"])["work_id"].as_i64().unwrap();
    let work = id.to_string();
    let before = ok(data, &["activity"])["last"].to_string();

    // s2 opens the work s1 left, notes a judgment on it and reads a page for it.
    let shown = result(benedict(data, &["work", "show", &work]).env("LIBRARY_SESSION", "s2").output().unwrap());
    assert_eq!(shown["initial"]["id"], id, "{shown}");
    result(benedict(data, &["work", "note", &work, "Turn the beds twice a month"]).env("LIBRARY_SESSION", "s2").output().unwrap());
    ok(data, &["read", "--session", "s2", "--work", &work, "entities/garden.md"]);

    let rows = ok(data, &["activity", "--after", &before])["rows"].clone();
    let brief: Vec<Value> = rows.as_array().unwrap().iter().map(|r| json!([r["did"], r["session"], r["sources"]])).collect();
    assert_eq!(
        brief,
        [
            json!(["show", "s2", [work]]),
            json!(["work", "s2", []]),
            json!(["read", "s2", ["entities/garden.md"]]),
            json!(["work", "s2", []])
        ],
        "{rows}"
    );

    // Opening the work is not one of its notes, and a work show without a session is kept without one.
    assert!(notes(data, id).iter().all(|(answer, _)| !answer.starts_with("show")), "{:?}", notes(data, id));
    let after = ok(data, &["activity", "--after", &before])["last"].to_string();
    ok(data, &["work", "show", &work]);
    let rows = ok(data, &["activity", "--after", &after])["rows"].clone();
    assert_eq!(rows[0]["did"], "show", "{rows}");
    assert_eq!(rows[0]["session"], "", "{rows}");
}
