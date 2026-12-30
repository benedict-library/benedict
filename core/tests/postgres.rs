//! A library on PostgreSQL: the index, semantic search and records work there as in SQLite, and an earlier SQLite
//! database moves over whole. Needs an empty PostgreSQL database in BENEDICT_TEST_PG (a connection URI) and psql;
//! without it the tests say so and pass.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::Command,
};

fn database() -> Option<String> {
    let url = std::env::var("BENEDICT_TEST_PG").ok().filter(|u| !u.is_empty());
    if url.is_none() {
        eprintln!("skipped: set BENEDICT_TEST_PG to an empty PostgreSQL database");
    }
    url
}

/// A new empty database beside the one in `url`, and its URI.
fn own_database(url: &str, name: &str) -> String {
    // Two commands: CREATE DATABASE cannot run inside the transaction one -c of two statements makes.
    let (drop, create) = (format!("DROP DATABASE IF EXISTS {name}"), format!("CREATE DATABASE {name}"));
    let status = Command::new("psql").args([url, "-v", "ON_ERROR_STOP=1", "-q", "-c", &drop, "-c", &create]).status().unwrap();
    assert!(status.success());
    let (base, query) = url.split_once('?').map_or((url, ""), |(b, q)| (b, q));
    let (server, _) = base.rsplit_once('/').unwrap();
    if query.is_empty() { format!("{server}/{name}") } else { format!("{server}/{name}?{query}") }
}

/// A stand-in embedding server that counts the texts it embeds.
fn embedder(asked: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> String {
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
            let texts = request["input"].as_array().unwrap();
            asked.fetch_add(texts.len(), std::sync::atomic::Ordering::SeqCst);
            let data: Vec<Value> = texts
                .iter()
                .enumerate()
                .map(|(i, text)| {
                    let animal = ["zebra", "horse", "stripes"].iter().any(|w| text.as_str().unwrap().to_lowercase().contains(w));
                    json!({"index": i, "embedding": if animal { [1.0, 0.0, 0.1] } else { [0.0, 1.0, 0.1] }})
                })
                .collect();
            let reply = json!({"data": data}).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len());
        }
    });
    url
}

struct Library {
    dir: tempfile::TempDir,
    project: String,
    embed: String,
    asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Library {
    fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let wiki = dir.path().join("wiki");
        fs::create_dir_all(&wiki).unwrap();
        fs::write(wiki.join("stripes.md"), "# Stripes\n\nA horse with black and white stripes.\n").unwrap();
        fs::write(wiki.join("refunds.md"), "# Refunds\n\nRefunds take five days. 환불은 닷새 걸립니다.\n").unwrap();
        fs::write(wiki.join("shipping.md"), "# Shipping\n\nShipping takes two days.\n").unwrap();
        let registry = json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}});
        fs::write(dir.path().join("library.json"), registry.to_string()).unwrap();
        let asked = std::sync::Arc::default();
        // Every run has its own project, so one test database serves them all.
        let project = format!("{name}-{}-{}", std::process::id(), dir.path().file_name().unwrap().to_string_lossy().trim_start_matches('.'));
        Library { embed: embedder(std::sync::Arc::clone(&asked)), asked, project, dir }
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    /// `postgres`: the connection URI, or the SQLite file beside the registry.
    fn cmd(&self, postgres: Option<&str>) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.current_dir(self.path())
            .env("LIBRARY_PROJECT", &self.project)
            .env("LIBRARY_ROOM_SOCKET", common::socket(self.path()))
            .env("LIBRARY_EMBED_URL", &self.embed)
            .env("LIBRARY_EMBED_MODEL", "fake-1")
            .env("LIBRARY_DB", self.path().join("library.sqlite3"))
            .env_remove("LIBRARY_DB_URL_FILE")
            .env_remove("LIBRARY_CONFIG");
        match postgres {
            Some(url) => cmd.env("LIBRARY_DB_URL", url),
            None => cmd.env_remove("LIBRARY_DB_URL"),
        };
        cmd
    }
    fn run(&self, postgres: Option<&str>, args: &[&str]) -> Value {
        let out = self.cmd(postgres).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn librarian(&self, postgres: Option<&str>) -> Value {
        let out = self.cmd(postgres).args(["librarian", "--iterations", "1", "--interval", "1"]).output().unwrap();
        let rows = String::from_utf8(out.stdout).unwrap();
        let last = rows.lines().last().unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        serde_json::from_str(last).unwrap()
    }
    fn embedded(&self) -> usize {
        self.asked.swap(0, std::sync::atomic::Ordering::SeqCst)
    }
}

#[test]
fn semantic_search_and_the_librarian_work_on_postgresql() {
    let Some(url) = database() else { return };
    let (url, library) = (Some(url.as_str()), Library::new("semantic"));
    let row = library.librarian(url);
    assert_eq!((&row["steps"]["vectors"]["status"], &row["steps"]["vectors"]["documents"]), (&json!("ok"), &json!(3)), "{row}");
    assert_eq!(library.librarian(url)["steps"]["vectors"]["documents"], 0);
    let _room = common::Room::start(|| library.cmd(url));
    let found = library.run(url, &["search", "zebra"]);
    assert_eq!((&found["engine"], &found["hits"][0]["path"]), (&json!("hybrid-rrf"), &json!("stripes.md")), "{found}");
    assert!(!library.path().join("library.sqlite3").exists(), "nothing went to SQLite");

    // A changed page is embedded again, a removed one is forgotten, and the running room sees both.
    fs::write(library.path().join("wiki/refunds.md"), "# Refunds\n\nRefunds take seven days.\n").unwrap();
    fs::remove_file(library.path().join("wiki/shipping.md")).unwrap();
    let row = library.librarian(url);
    assert_eq!((&row["steps"]["vectors"]["documents"], &row["steps"]["vectors"]["removed"]), (&json!(1), &json!(1)), "{row}");
    let found = library.run(url, &["search", "seven"]);
    assert_eq!(found["hits"][0]["path"], "refunds.md", "{found}");
    // An index written by 0.4.1 or earlier, with a row for each word, is taken over where it is.
    let psql = |sql: &str| {
        let status = Command::new("psql").args([url.unwrap(), "-v", "ON_ERROR_STOP=1", "-qc", sql]).status().unwrap();
        assert!(status.success());
    };
    psql(&format!(
        "BEGIN; CREATE TABLE benedict_terms (project TEXT, library TEXT, word TEXT, path TEXT, freq BIGINT);
        INSERT INTO benedict_terms SELECT project, library, 'seven', path, 1 FROM benedict_words WHERE project='{0}' AND path='refunds.md';
        DELETE FROM benedict_words WHERE project='{0}' AND path='refunds.md';
        UPDATE benedict_index_state SET indexed_at='earlier' WHERE project='{0}'; COMMIT",
        library.project
    ));
    assert_eq!(library.run(url, &["search", "seven"])["hits"][0]["path"], "refunds.md");
    // Vectors computed elsewhere.
    let hash = {
        use sha2::{Digest, Sha256};
        fs::write(library.path().join("wiki/mule.md"), "# Mule\n\nA mule carries loads.\n").unwrap();
        format!("{:x}", Sha256::digest(fs::read(library.path().join("wiki/mule.md")).unwrap()))
    };
    library.run(url, &["index"]);
    fs::write(library.path().join("v.jsonl"), json!({"path":"mule.md","hash":hash,"vector":[1.0, 0.0, 0.1]}).to_string()).unwrap();
    library.embedded();
    let kept = library.run(url, &["import", "vectors", "--model", "fake-1", "v.jsonl"]);
    assert_eq!((&kept["imported"], &kept["with_vectors"], library.embedded()), (&json!(1), &json!(3), 0), "{kept}");
}

#[test]
fn the_librarian_reads_a_pdf_on_the_shelf_into_postgresql() {
    let Some(url) = database() else { return };
    let (url, library) = (Some(url.as_str()), Library::new("shelf-text"));
    let shelf = library.path().join("shelf");
    fs::create_dir_all(&shelf).unwrap();
    fs::write(shelf.join("report.pdf"), b"%PDF-1.7\0binary").unwrap();
    let registry = json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","shelf_root":"shelf","central":true}}});
    fs::write(library.path().join("library.json"), registry.to_string()).unwrap();
    let reader = library.path().join("reader.sh");
    fs::write(&reader, "#!/bin/sh\nprintf 'The harvest ledger, pages %s' \"$2\" > \"$3\"\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&reader, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let cycle = || {
        let out = library
            .cmd(url)
            .args(["librarian", "--iterations", "1", "--interval", "1"])
            .env("BENEDICT_READER", &reader)
            .env("LIBRARY_SHELF_READ", "pdf")
            .output()
            .unwrap();
        let rows = String::from_utf8(out.stdout).unwrap();
        let last = rows.lines().last().unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        serde_json::from_str::<Value>(last).unwrap()
    };
    let row = cycle();
    let step = &row["steps"]["shelf_text"];
    assert_eq!((&step["status"], &step["read"], &step["left"]), (&json!("ok"), &json!(1), &json!(0)), "{row}");
    // The next cycle finds it read and reads nothing again.
    assert_eq!(cycle()["steps"]["shelf_text"]["read"], 0);
    let _room = common::Room::start(|| library.cmd(url));
    let found = library.run(url, &["search", "harvest ledger"]);
    let hit = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["path"] == "shelf:report.pdf")
        .unwrap_or_else(|| panic!("the read PDF is found: {found}"));
    assert!(hit.get("changed").is_none_or(|c| c == false), "{hit}");
    assert!(!library.path().join("library.sqlite3").exists(), "nothing went to SQLite");
}

#[test]
fn a_sqlite_database_moves_over_whole_and_once() {
    let Some(url) = database() else { return };
    // Records move with their numbers, which other tests' records in a shared database already hold: this one has its own.
    let url = own_database(&url, &format!("benedict_move_{}", std::process::id()));
    let (url, library) = (Some(url.as_str()), Library::new("move"));
    library.librarian(None);
    let (saved, before) = {
        let _room = common::Room::start(|| library.cmd(None));
        let saved = library.run(None, &["record", "--room", "search", "--question", "옛 기록\t탭과\n줄바꿈, 역슬래시 \\"]);
        library.run(None, &["save", "환불은 며칠?", "닷새입니다.", "--refs", "refunds.md"]);
        (saved, library.run(None, &["search", "zebra"]))
    };
    library.embedded();
    let moved = library.run(url, &["import", "database", "library.sqlite3"]);
    assert_eq!((&moved["status"], &moved["tables"]["benedict_catalog"], &moved["tables"]["benedict_vectors"]), (&json!("ok"), &json!(3), &json!(3)), "{moved}");

    // Same records under the same numbers, and the next record takes the next one.
    let id = saved["id"].to_string();
    assert_eq!(library.run(url, &["recall", "--id", &id])["question"], saved["question"]);
    let records = moved["tables"]["benedict_room_records"].as_i64().unwrap();
    let _room = common::Room::start(|| library.cmd(url));
    let next = library.run(url, &["record", "--room", "search", "--question", "새 기록"]);
    assert!(next["id"].as_i64().unwrap() > records, "{next}");

    // The search answers the same, and nothing is embedded again.
    let after = library.run(url, &["search", "zebra"]);
    let hits = |v: &Value| v["hits"].as_array().unwrap().iter().map(|h| h["path"].clone()).collect::<Vec<_>>();
    assert_eq!((hits(&after), &after["engine"]), (hits(&before), &json!("hybrid-rrf")));
    assert_eq!(library.run(url, &["search", "--question", "환불은 며칠?", "환불"])["asked"][0]["answer"], "닷새입니다.");
    library.embedded();
    assert_eq!((&library.librarian(url)["steps"]["vectors"]["documents"], library.embedded()), (&json!(0), 0));

    // A second import would double the records.
    let again = library.cmd(url).args(["import", "database", "library.sqlite3"]).output().unwrap();
    assert!(!again.status.success() && String::from_utf8_lossy(&again.stderr).contains("already has rows"));
}

/// Reading the shelf asks the database while the index is being written. Both ways of writing while reading are here:
/// a first index, and more changed documents than are held in memory. The wiki is large enough that the writing
/// session has the lock, if it takes one, well before the shelf is read.
#[test]
fn an_index_written_while_the_shelf_is_read_does_not_wait_for_itself() {
    let Some(url) = database() else { return };
    let (url, library) = (Some(url.as_str()), Library::new("self-lock"));
    fs::create_dir_all(library.path().join("shelf")).unwrap();
    let registry = json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","shelf_root":"shelf","central":true}}});
    fs::write(library.path().join("library.json"), registry.to_string()).unwrap();
    let write_pages = |edition: &str| {
        for page in 0..2100 {
            let words: String = (0..60).map(|w| format!("{edition}{page}x{w} ")).collect();
            fs::write(library.path().join(format!("wiki/page{page}.md")), format!("# Page {page}\n\n{words}\n")).unwrap();
        }
    };
    let index = || {
        let out = library.path().join("index.json");
        let mut child = library.cmd(url).arg("index").stdout(fs::File::create(&out).unwrap()).spawn().unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(100);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() > end {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("the index waits for its own lock");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert!(status.success());
        serde_json::from_slice::<Value>(&fs::read(&out).unwrap()).unwrap()
    };
    // The library starts with three pages of its own.
    write_pages("first");
    assert_eq!(index()["documents"], 2103);
    write_pages("second");
    let row = index();
    assert_eq!((&row["documents"], &row["changed"]), (&json!(2103), &json!(2100)), "{row}");
    assert_eq!(index()["changed"], 0);
}

#[test]
fn reading_records_does_not_wait_for_another_reader() {
    let Some(url) = database() else { return };
    // Its own database: the reader below holds the table all records share.
    let url = own_database(&url, "records_beside_a_reader");
    let library = Library::new("beside");
    let _room = common::Room::start(|| library.cmd(Some(&url)));
    library.run(Some(&url), &["save", "How long do refunds take?", "Five days.", "--refs", "refunds.md"]);
    // A search that reads the records for a while, as one over a long history does.
    let mut reader = Command::new("psql")
        .args([url.as_str(), "-qAt", "-c", "SELECT count(*), pg_sleep(3) FROM benedict_room_records"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let began = std::time::Instant::now();
    let found = library.run(Some(&url), &["recall", "--question", "How long do refunds take?"]);
    let took = began.elapsed();
    assert_eq!(found["records"][0]["answer"], "Five days.", "{found}");
    let reading = reader.try_wait().unwrap().is_none();
    reader.wait().unwrap();
    assert!(took < std::time::Duration::from_millis(1500), "waited {took:?} for the other reader");
    assert!(reading, "the reader ended too soon to tell");
    // A table an earlier release made still gains the columns it lacks.
    let old = ["-qc", "ALTER TABLE benedict_room_records DROP COLUMN agent, DROP COLUMN filed_at"];
    assert!(Command::new("psql").arg(&url).args(old).status().unwrap().success());
    let found = library.run(Some(&url), &["recall", "--question", "How long do refunds take?"]);
    let kept = &found["records"][0];
    assert_eq!((&kept["answer"], &kept["agent"]), (&json!("Five days."), &json!("")), "{found}");
}

#[test]
fn a_search_on_postgresql_shows_unfiled_notes_and_answers_newest_first() {
    let Some(url) = database() else { return };
    let (url, library) = (Some(url.as_str()), Library::new("notes"));
    library.librarian(url);
    let _room = common::Room::start(|| library.cmd(url));
    let work = library.run(url, &["work", "open", "Refund days", "How many days do refunds take?"]);
    let id = work["initial"]["id"].to_string();
    for note in ["Refunds take five days, says the page.", "Refunds take seven days, says the shop."] {
        library.run(url, &["work", "note", &id, note, "refunds.md"]);
    }
    library.run(url, &["save", "How many days do refunds take?", "Five days.", "--refs", "refunds.md"]);
    let found = library.run(url, &["search", "--json", "refunds take days"]);
    let notes: Vec<&str> = found["worked"].as_array().unwrap_or_else(|| panic!("{found}")).iter().map(|r| r["answer"].as_str().unwrap()).collect();
    assert_eq!(notes, ["Refunds take seven days, says the shop.", "Refunds take five days, says the page."], "{found}");
    assert_eq!((&found["worked"][0]["question"], found["asked"].as_array().unwrap().len()), (&json!("Refund days"), 1), "{found}");
    // A judgment stays findable when more notes than a search looks at came after it.
    let later = format!("INSERT INTO benedict_room_records (project, library, room, question, query, answer, source, at, kind)
        SELECT project, library, room, question, query, 'read refunds.md', source, at, kind FROM benedict_room_records, generate_series(1, 3001)
        WHERE query='work/{id}' AND answer LIKE 'Refunds take five%'");
    assert!(Command::new("psql").args([url.unwrap(), "-qAtc", &later]).status().unwrap().success());
    let found = library.run(url, &["search", "--json", "refunds take days"]);
    assert_eq!(found["worked"].as_array().map(Vec::len), Some(2), "{found}");
    let psql = Command::new("psql").args([url.unwrap(), "-qAtc", "SELECT count(*) FROM pg_indexes WHERE indexname IN ('benedict_room_unfiled','benedict_room_tasks','benedict_room_findings')"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&psql.stdout).trim(), "3");
}
