// What a search shows beside its hits from the registry alone: today's pages and the terms in the question
// (sections.today, terms), the meeting room's tasks that share the question's words, a session that is not shown
// the same side line twice, and the question's vector handed to the side command on its standard input.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
};

fn benedict(data: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .args(args)
        .current_dir(data)
        .env("TZ", "UTC0")
        .env("LIBRARY_PROJECT", "sections")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    for name in [
        "LIBRARY_DB_URL",
        "LIBRARY_DB_URL_FILE",
        "LIBRARY_DB",
        "LIBRARY_ROOM_HOME",
        "LIBRARY_WEB_CMD",
        "LIBRARY_SIDE_CMD",
        "LIBRARY_SIDE_TIMEOUT",
        "LIBRARY_SESSION",
        "LIBRARY_EMBED_URL",
        "LIBRARY_LANG",
    ] {
        command.env_remove(name);
    }
    command
}

fn result(out: Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn ok(data: &Path, args: &[&str]) -> Value {
    result(benedict(data, args).output().unwrap())
}

fn write(data: &Path, rel: &str, body: &str) {
    let path = data.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

/// Today in UTC as the pages name it (YYMMDD).
fn today() -> String {
    let out = Command::new("date").args(["-u", "+%y%m%d"]).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn registry(data: &Path, row: Value) {
    write(data, "library.json", &json!({"version":1,"libraries":{"main":row}}).to_string());
}

/// A library with pages of today and of an earlier day, and a terms file.
fn library(data: &Path, row: Value) {
    registry(data, row);
    let day = today();
    write(data, "wiki/entities/garden.md", "# Garden\nGarden policy.\n");
    write(data, &format!("wiki/queries/{day}_garden_plan.md"), "# Plan\nGarden plan.\n");
    write(data, &format!("wiki/queries/{day}_roads.md"), "# Roads\nPaving.\n");
    write(data, "wiki/queries/200101_garden_old.md", "# Old\nAn old garden note.\n");
    write(
        data,
        "terms.json",
        &json!([
            {"표준어":"정원","별칭":["garden"],"실체":"the planted ground beside the house","절":"places"},
            {"표준어":"도로","별칭":["road"],"실체":"paved way","절":"places"}
        ])
        .to_string(),
    );
    ok(data, &["index"]);
}

fn lines(v: &Value) -> Vec<String> {
    v.as_array().map(|l| l.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned)).collect()).unwrap_or_default()
}

#[cfg(unix)]
#[test]
fn todays_pages_and_the_terms_in_the_question_come_from_the_registry_alone() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let row = json!({"wiki_root":"wiki","central":true,"terms":"terms.json",
        "sections":{"today":{"dirs":["queries"]},"decisions":{"sql":"select 1"}}});
    library(data, row);
    let _room = common::Room::start(|| benedict(data, &[]));
    let found = ok(data, &["search", "garden"]);
    // Today's pages that hold a question word; the earlier day and the page without the word are left out.
    assert_eq!(lines(&found["today"]), [format!("{}_garden_plan.md", today())], "{found}");
    let terms = lines(&found["terms"]);
    assert_eq!(terms.len(), 1, "{found}");
    assert!(terms[0].starts_with("garden → 정원"), "{terms:?}");
    assert!(terms[0].contains("the planted ground"), "{terms:?}");
    // A choice this search does not use is named when the registry is read.
    assert_eq!(found["unused"], json!(["sections.decisions"]), "{found}");
    let text = benedict(data, &["search", "--text", "garden"]).output().unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("## Today's pages\n"), "{text}");
    assert!(text.contains("## Terms\n"), "{text}");
    assert!(text.contains("sections.decisions"), "{text}");
    // Without the choices nothing is added.
    registry(data, json!({"wiki_root":"wiki","central":true}));
    let plain = ok(data, &["search", "garden"]);
    assert!(plain.get("today").is_none() && plain.get("terms").is_none() && plain.get("unused").is_none(), "{plain}");
    // A choice of the wrong shape is refused.
    registry(data, json!({"wiki_root":"wiki","central":true,"sections":{"today":{"dirs":["/etc"]}}}));
    assert!(!benedict(data, &["search", "garden"]).output().unwrap().status.success());
}

#[cfg(unix)]
#[test]
fn the_meeting_rooms_tasks_that_share_the_question_words_come_with_the_hits_unless_turned_off() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    library(data, json!({"wiki_root":"wiki","central":true}));
    let db = data.join("records.sqlite");
    let with_db = || {
        let mut command = benedict(data, &[]);
        command.env("LIBRARY_DB", &db);
        command
    };
    assert!(with_db().arg("index").output().unwrap().status.success());
    let _room = common::Room::start(with_db);
    for question in ["garden watering plan", "budget review"] {
        let out = with_db()
            .args(["room", "task", "--library", "main", "--question", question, "--source", "test"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let search = |extra: &[&str]| result(with_db().args(["search"]).args(extra).output().unwrap());
    let found = search(&["--question", "garden watering", "garden"]);
    let tasks = found["tasks"].as_array().unwrap_or_else(|| panic!("{found}"));
    assert_eq!(tasks.len(), 1, "{found}");
    assert_eq!(tasks[0]["question"], "garden watering plan");
    assert!(tasks[0]["id"].as_i64().unwrap() > 0);
    // A question that shares no word shows none.
    assert!(search(&["roads"]).get("tasks").is_none());
    // Turned off in the registry.
    registry(data, json!({"wiki_root":"wiki","central":true,"sections":{"tasks":false}}));
    assert!(search(&["--question", "garden watering", "garden"]).get("tasks").is_none());
}

#[cfg(unix)]
#[test]
fn a_session_is_not_shown_the_same_side_line_twice_and_all_shows_every_line() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let row = json!({"wiki_root":"wiki","central":true,"terms":"terms.json","sections":{"today":{"dirs":["queries"]}}});
    library(data, row);
    write(data, "side.sh", "echo '## Decisions'\necho 'Sample decision record'\n");
    let _room = common::Room::start(|| benedict(data, &[]));
    let search = |session: Option<&str>, extra: &[&str]| {
        let mut command = benedict(data, &["search"]);
        command.args(extra).arg("garden").env("LIBRARY_SIDE_CMD", format!("sh '{}'", data.join("side.sh").display()));
        if let Some(s) = session {
            command.env("LIBRARY_SESSION", s);
        }
        result(command.output().unwrap())
    };
    let first = search(Some("s-1"), &[]);
    assert_eq!(lines(&first["today"]).len(), 1, "{first}");
    assert_eq!(lines(&first["terms"]).len(), 1, "{first}");
    assert!(first["side"]["output"].as_str().unwrap().contains("Sample decision record"));
    assert!(first.get("seen").is_none(), "{first}");
    // The same session again: the lines it was shown are left out and counted; the side's headings stay.
    let again = search(Some("s-1"), &[]);
    assert!(lines(&again["today"]).is_empty(), "{again}");
    assert!(lines(&again["terms"]).is_empty(), "{again}");
    let side = again["side"]["output"].as_str().unwrap();
    assert!(!side.contains("Sample decision record") && side.contains("## Decisions"), "{side}");
    assert_eq!(again["seen"], 3, "{again}");
    // --all shows them, the session flag works like the variable, and another session or none sees all.
    let all = search(Some("s-1"), &["--all"]);
    assert_eq!(lines(&all["today"]).len(), 1, "{all}");
    assert!(all.get("seen").is_none());
    assert_eq!(search(None, &["--session", "s-1"])["seen"], 3);
    assert_eq!(lines(&search(Some("s-2"), &[])["today"]).len(), 1);
    assert_eq!(lines(&search(None, &[])["today"]).len(), 1);
    assert_eq!(lines(&search(None, &[])["today"]).len(), 1);
}

/// A stand-in embedding server: every text gets the same vector.
fn embedder() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            let data: Vec<Value> = (0..request["input"].as_array().unwrap().len())
                .map(|i| json!({"index": i, "embedding": [0.6, 0.8]}))
                .collect();
            let reply = json!({"data": data}).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len());
        }
    });
    url
}

#[cfg(unix)]
#[test]
fn the_side_command_reads_the_question_vector_the_search_made_on_its_standard_input() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    registry(data, json!({"wiki_root":"wiki","central":true}));
    write(data, "wiki/garden.md", "# Garden\nGarden policy.\n");
    write(data, "side.sh", "cat > \"$SAMPLE_VECTOR\"\necho done\n");
    let url = embedder();
    let with = |embed: bool| {
        let mut command = benedict(data, &[]);
        command.env("LIBRARY_EMBED_MODEL", "fake-1");
        if embed {
            command.env("LIBRARY_EMBED_URL", &url);
        }
        command
    };
    let _room = common::Room::start(|| with(true));
    let out = with(true).args(["librarian", "--iterations", "1", "--interval", "1"]).output().unwrap();
    let cycle = String::from_utf8_lossy(&out.stdout);
    let cycle: Value = serde_json::from_str(cycle.lines().last().unwrap_or("{}")).unwrap();
    assert_eq!(cycle["steps"]["vectors"]["status"], "ok", "{cycle}");
    let vector = data.join("vector.json");
    let search = |embed: bool| {
        let mut command = with(embed);
        command
            .args(["search", "garden"])
            .env("LIBRARY_SIDE_CMD", format!("sh '{}'", data.join("side.sh").display()))
            .env("SAMPLE_VECTOR", &vector);
        result(command.output().unwrap())
    };
    let found = search(true);
    assert_eq!(found["semantic"]["status"], "ok", "{found}");
    assert_eq!(found["side"]["exit_code"], 0, "{found}");
    let sent: Value = serde_json::from_str(fs::read_to_string(&vector).unwrap().trim()).unwrap();
    assert_eq!(sent, json!([0.6, 0.8]));
    // The vector is the side command's; the result does not carry it.
    assert!(found.get("query_vector").is_none());
}
