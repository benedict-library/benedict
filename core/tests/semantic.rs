//! Semantic search: the librarian embeds documents through an embedding server, the search room
//! fuses the word ranking with the vector ranking, and a missing server leaves the word results.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
};

/// A stand-in embedding server: texts about animals point one way, every other text another.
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
            let data: Vec<Value> = request["input"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, text)| {
                    // A picture comes as {"text", "image"}; the test's pictures say in their bytes what they show.
                    let picture = text["image"].as_str().map(bytes_of).unwrap_or_default();
                    if picture.windows(6).any(|w| w == b"broken") {
                        return Value::Null;
                    }
                    let picture = String::from_utf8_lossy(&picture).to_string();
                    let text = format!("{} {picture}", text["text"].as_str().or(text.as_str()).unwrap()).to_lowercase();
                    let animal = ["zebra", "horse", "stripes"].iter().any(|w| text.contains(w));
                    json!({"index": i, "embedding": if animal { [1.0, 0.0, 0.1] } else { [0.0, 1.0, 0.1] }})
                })
                .collect();
            let (status, reply) = if data.iter().any(Value::is_null) {
                ("400 Bad Request", json!({"error": "cannot identify image file"}).to_string())
            } else {
                ("200 OK", json!({"data": data}).to_string())
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{reply}", reply.len());
        }
    });
    url
}

/// The bytes a base64 text stands for.
fn bytes_of(text: &str) -> Vec<u8> {
    let digit = |c: u8| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|d| *d == c);
    let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for d in text.bytes().filter_map(digit) {
        held = held << 6 | d as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    out
}

/// An address where nothing listens.
fn gone() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

struct Library {
    dir: tempfile::TempDir,
}

impl Library {
    fn new() -> Self {
        let library = Library { dir: tempfile::tempdir().unwrap() };
        let wiki = library.path().join("wiki");
        fs::create_dir_all(&wiki).unwrap();
        fs::write(wiki.join("stripes.md"), "# Stripes\n\nA horse with black and white stripes.\n").unwrap();
        fs::write(wiki.join("refunds.md"), "# Refunds\n\nRefunds take five days.\n").unwrap();
        fs::write(wiki.join("shipping.md"), "# Shipping\n\nShipping takes two days.\n").unwrap();
        fs::write(
            library.path().join("library.json"),
            json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
        )
        .unwrap();
        library
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn cmd(&self, url: Option<&str>, model: &str) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.current_dir(self.path())
            .env("LIBRARY_PROJECT", "semantic")
            .env("LIBRARY_ROOM_SOCKET", common::socket(self.path()))
            .env("LIBRARY_EMBED_MODEL", model)
            .env_remove("LIBRARY_DB")
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_DB_URL_FILE")
            .env_remove("LIBRARY_CONFIG");
        match url {
            Some(url) => cmd.env("LIBRARY_EMBED_URL", url),
            None => cmd.env_remove("LIBRARY_EMBED_URL"),
        };
        cmd
    }
    fn run(&self, url: Option<&str>, args: &[&str]) -> Output {
        self.cmd(url, "fake-1").args(args).output().unwrap()
    }
    fn librarian(&self, url: Option<&str>, model: &str) -> Value {
        let out = self
            .cmd(url, model)
            .args(["librarian", "--iterations", "1", "--interval", "1"])
            .output()
            .unwrap();
        let rows = String::from_utf8(out.stdout).unwrap();
        serde_json::from_str(rows.lines().last().unwrap()).unwrap()
    }
}

fn json_of(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
}

fn paths(result: &Value) -> Vec<&str> {
    result["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap()).collect()
}

#[test]
fn a_part_found_by_meaning_shows_its_sentences_at_their_place_in_the_original() {
    let url = embedder();
    let library = Library::new();
    let shelf = library.path().join("project");
    fs::create_dir_all(&shelf).unwrap();
    let filler = (0..60).map(|i| format!("Parcel {i} leaves on time.\n")).collect::<String>();
    fs::write(shelf.join("log.md"), format!("# Log\n{filler}\n## Field\n\nBlack and white stripes were seen.\n\n## End\n{filler}")).unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true,"shelf_root":"project","shelf_passages":true}}}).to_string(),
    )
    .unwrap();
    library.librarian(Some(&url), "fake-1");
    let _room = common::Room::start(|| library.cmd(Some(&url), "fake-1"));
    // The question shares no word with the log.
    let found = json_of(&library.run(Some(&url), &["search", "zebra"]));
    let place = json!({"path":"shelf:log.md","line":65,"text":"Black and white stripes were seen."});
    assert!(found["lines"].as_array().unwrap().contains(&place), "{found}");
}

#[test]
fn a_room_on_ones_own_computer_embeds_the_passages_of_a_long_document_and_not_the_same_text_again_as_a_whole() {
    let url = embedder();
    let library = Library::new();
    let shelf = library.path().join("project");
    fs::create_dir_all(&shelf).unwrap();
    let filler = (0..60).map(|i| format!("Parcel {i} leaves on time.\n")).collect::<String>();
    fs::write(shelf.join("log.md"), format!("# Log\n{filler}\n## Field\n\nBlack and white stripes were seen.\n")).unwrap();
    fs::write(shelf.join("short.md"), "# Short\n\nOne line.\n").unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true,"shelf_root":"project","shelf_passages":true}}}).to_string(),
    )
    .unwrap();
    assert!(library.run(Some(&url), &["index"]).status.success());
    let _room = common::Room::start(|| {
        let mut cmd = library.cmd(Some(&url), "fake-1");
        cmd.env("LIBRARY_CARE", "1").env("LIBRARY_CONFIG", library.path().join("library.json"));
        cmd
    });
    let began = std::time::Instant::now();
    let found = loop {
        let found = json_of(&library.run(Some(&url), &["search", "zebra"]));
        if found["semantic"]["status"] == "ok" {
            break found;
        }
        assert!(began.elapsed().as_secs() < 20, "every text has a vector and the search says so: {found}");
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    assert!(paths(&found)[..2].iter().any(|p| p.starts_with("shelf:log.md#L")), "{found}");
    let db = rusqlite::Connection::open(library.path().join("library.sqlite3")).unwrap();
    let mut rows = db.prepare("SELECT DISTINCT path FROM benedict_vectors WHERE path LIKE 'shelf:%'").unwrap();
    let embedded: Vec<String> = rows.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert!(embedded.iter().any(|p| p == "shelf:short.md"), "{embedded:?}");
    assert!(embedded.iter().any(|p| p.starts_with("shelf:log.md#L")), "{embedded:?}");
    assert!(!embedded.iter().any(|p| p == "shelf:log.md"), "its passages hold all of it: {embedded:?}");
}

/// The installers start a librarian beside the room, and both read the same settings.
#[test]
fn the_librarian_beside_a_room_keeps_the_same_vectors_as_the_room() {
    let url = embedder();
    let library = Library::new();
    let shelf = library.path().join("project");
    fs::create_dir_all(&shelf).unwrap();
    let filler = (0..60).map(|i| format!("Parcel {i} leaves on time.\n")).collect::<String>();
    fs::write(shelf.join("log.md"), format!("# Log\n{filler}\n## Field\n\nBlack and white stripes were seen.\n")).unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true,"shelf_root":"project","shelf_passages":true}}}).to_string(),
    )
    .unwrap();
    let whole = |care: &str| {
        let out = library
            .cmd(Some(&url), "fake-1")
            .args(["librarian", "--iterations", "1", "--interval", "1"])
            .env("LIBRARY_CARE", care)
            .output()
            .unwrap();
        let row: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(row["steps"]["vectors"]["status"], "ok", "{row}");
        let db = rusqlite::Connection::open(library.path().join("library.sqlite3")).unwrap();
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert!(count("SELECT count(*) FROM benedict_vectors WHERE path LIKE 'shelf:log.md#L%'") > 0, "its passages have vectors");
        count("SELECT count(*) FROM benedict_vectors WHERE path='shelf:log.md'") > 0
    };
    assert!(!whole("1"), "the room removes this vector, so the librarian does not make it again");
    assert!(whole("0"), "a library that does not keep itself embeds the original as a whole too");
}

#[test]
fn vectors_find_a_page_that_shares_no_word_with_the_question() {
    let url = embedder();
    let library = Library::new();
    let row = library.librarian(Some(&url), "fake-1");
    let vectors = &row["steps"]["vectors"];
    assert_eq!(vectors["status"], "ok", "{row}");
    assert_eq!(vectors["documents"], 3);
    let _room = common::Room::start(|| library.cmd(Some(&url), "fake-1"));
    let out = library.run(Some(&url), &["search", "zebra"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let result = json_of(&out);
    assert_eq!(result["engine"], "hybrid-rrf");
    assert_eq!(result["semantic"]["status"], "ok");
    assert_eq!(paths(&result)[0], "stripes.md");
    // The golden-set evaluation records the engine that answered.
    fs::write(library.path().join("golden.jsonl"), json!({"q":"zebra","answer_doc":"stripes.md"}).to_string()).unwrap();
    let out = library.run(Some(&url), &["evaluate", "--golden", "golden.jsonl"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report = json_of(&out);
    assert_eq!(report["engine"], "hybrid-rrf");
    assert_eq!(report["semantic"]["status"], "ok");
    assert_eq!(report["rows"][0]["rank"], 1);
}

#[test]
fn a_catalog_limited_to_cards_is_ranked_by_meaning_too() {
    let url = embedder();
    let library = Library::new();
    let row = json!({"wiki_root":"wiki","central":true,"cards":["s"]});
    fs::write(library.path().join("library.json"), json!({"version":1,"libraries":{"main":row}}).to_string()).unwrap();
    library.librarian(Some(&url), "fake-1");
    let _room = common::Room::start(|| library.cmd(Some(&url), "fake-1"));
    // No card holds the word; the one about animals is nearest in meaning.
    let result = json_of(&library.run(Some(&url), &["search", "zebra"]));
    let rows: Vec<&str> = result["catalog"].as_array().unwrap().iter().map(|r| r["path"].as_str().unwrap()).collect();
    assert_eq!(rows, ["stripes.md", "shipping.md"]);
}

#[test]
fn without_an_embedding_server_search_uses_words_and_says_so() {
    let library = Library::new();
    library.run(None, &["index"]);
    let _room = common::Room::start(|| library.cmd(None, "fake-1"));
    let out = library.run(None, &["search", "refunds"]);
    assert!(out.status.success());
    let result = json_of(&out);
    assert_eq!(result["engine"], "lexical-bm25");
    assert_eq!(result["semantic"]["status"], "not_configured");
    assert_eq!(paths(&result), ["refunds.md"]);
}

#[test]
fn a_server_that_stops_leaves_the_word_results_and_exit_status_1() {
    let url = embedder();
    let library = Library::new();
    library.librarian(Some(&url), "fake-1");
    let down = gone();
    let _room = common::Room::start(|| library.cmd(Some(&down), "fake-1"));
    let out = library.run(Some(&down), &["search", "refunds"]);
    assert_eq!(out.status.code(), Some(1));
    let result = json_of(&out);
    assert_eq!(result["semantic"]["status"], "failed");
    assert_eq!(result["engine"], "lexical-bm25");
    assert_eq!(paths(&result), ["refunds.md"]);
}

#[test]
fn the_librarian_records_a_failed_server_and_finishes_the_cycle() {
    let library = Library::new();
    let down = gone();
    // The cycle journals through the room, so it runs with one.
    let _room = common::Room::start(|| library.cmd(Some(&down), "fake-1"));
    let row = library.librarian(Some(&down), "fake-1");
    assert_eq!(row["steps"]["vectors"]["status"], "failed", "{row}");
    assert!(row["steps"]["vectors"]["error"].is_string());
    assert_ne!(row["status"], "failed", "{row}");
    assert!(row["steps"]["transcripts"].is_object(), "the cycle went on: {row}");
}

#[test]
fn only_changed_pages_are_embedded_again_and_a_new_model_embeds_all() {
    let url = embedder();
    let library = Library::new();
    assert_eq!(library.librarian(Some(&url), "fake-1")["steps"]["vectors"]["documents"], 3);
    assert_eq!(library.librarian(Some(&url), "fake-1")["steps"]["vectors"]["documents"], 0);
    fs::write(library.path().join("wiki/refunds.md"), "# Refunds\n\nRefunds take seven days.\n").unwrap();
    fs::remove_file(library.path().join("wiki/shipping.md")).unwrap();
    let row = library.librarian(Some(&url), "fake-1");
    assert_eq!(row["steps"]["vectors"]["documents"], 1, "{row}");
    assert_eq!(row["steps"]["vectors"]["removed"], 1, "{row}");
    assert_eq!(library.librarian(Some(&url), "fake-2")["steps"]["vectors"]["documents"], 2);
}

/// An embedding server like `embedder` that never answers a request about refunds.
fn stalls_on_refunds() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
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
                if request.to_string().to_lowercase().contains("refunds") {
                    // Wait for the client to close when its deadline expires.
                    let _ = std::io::copy(&mut reader, &mut std::io::sink());
                    return;
                }
                let data: Vec<Value> = (0..request["input"].as_array().unwrap().len())
                    .map(|i| json!({"index": i, "embedding": [0.0, 1.0, 0.1]}))
                    .collect();
                let reply = json!({"data": data}).to_string();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len());
            });
        }
    });
    url
}

#[test]
fn a_document_the_server_does_not_answer_is_left_with_its_reason_and_the_next_is_embedded() {
    let library = Library::new();
    library.librarian(Some(&embedder()), "fake-1");
    // Simulate a warmed-up local embedder so retry deadlines are short and independent of host speed.
    rusqlite::Connection::open(library.path().join("library.sqlite3"))
        .unwrap()
        .execute_batch(
            "DELETE FROM benedict_embed_pace;
             INSERT INTO benedict_embed_pace
             SELECT 'semantic', 'main', seq, '', 0.01, 0
             FROM (SELECT 1 AS seq UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5);",
        )
        .unwrap();
    let wiki = library.path().join("wiki");
    fs::write(wiki.join("refunds.md"), "# Refunds\n\nRefunds take seven days.\n").unwrap();
    fs::write(wiki.join("tracking.md"), "# Tracking\n\nTracking numbers come by mail.\n").unwrap();
    let row = library.librarian(Some(&stalls_on_refunds()), "fake-1");
    let vectors = &row["steps"]["vectors"];
    assert_eq!(vectors["status"], "partial", "{row}");
    assert_eq!(vectors["documents"], 1, "the page after the one cut was embedded: {row}");
    assert_eq!(vectors["left"]["cut"], 1, "{row}");
    assert_eq!(vectors["left"]["first"][0], json!({"path":"refunds.md","reason":"cut"}));
}

/// The documents with a vector in the library's database.
fn embedded(library: &Library) -> i64 {
    let db = rusqlite::Connection::open(library.path().join("library.sqlite3")).unwrap();
    db.query_row("SELECT count(DISTINCT path) FROM benedict_vectors", [], |r| r.get(0)).unwrap_or(0)
}

fn caring_room(library: &Library, url: &str, seconds: &str, rest: &str) -> common::Room {
    assert!(library.run(Some(url), &["index"]).status.success());
    common::Room::start(|| {
        let mut cmd = library.cmd(Some(url), "fake-1");
        cmd.env("LIBRARY_CARE", "1")
            .env("LIBRARY_CONFIG", library.path().join("library.json"))
            .env("LIBRARY_EMBED_SECONDS", seconds)
            .env("LIBRARY_EMBED_REST", rest);
        cmd
    })
}

#[test]
fn a_room_on_ones_own_computer_embeds_for_its_minute_and_leaves_the_rest_to_a_later_cycle() {
    let url = embedder();
    let library = Library::new();
    // No time to embed: each cycle embeds one document, and the next cycle comes only after the rest.
    let _room = caring_room(&library, &url, "0", "600");
    let began = std::time::Instant::now();
    while embedded(&library) == 0 {
        assert!(began.elapsed().as_secs() < 20, "the first cycle embeds a document");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert_eq!(embedded(&library), 1, "the other documents wait for the next cycle");
}

/// Whether a document has its vector.
fn has_vector(library: &Library, path: &str) -> bool {
    let db = rusqlite::Connection::open(library.path().join("library.sqlite3")).unwrap();
    db.query_row("SELECT count(*) FROM benedict_vectors WHERE path=?1", [path], |r| r.get::<_, i64>(0)).unwrap_or(0) > 0
}

#[test]
fn what_was_written_last_is_embedded_first_and_a_long_page_of_the_same_day_after_the_short_ones() {
    let url = embedder();
    let library = Library::new();
    let wiki = library.path().join("wiki");
    // The three pages wait since last month; two are written today, and the long one would take a whole cycle.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 86_400);
    for page in ["stripes.md", "refunds.md", "shipping.md"] {
        fs::File::options().write(true).open(wiki.join(page)).unwrap().set_modified(old).unwrap();
    }
    fs::write(wiki.join("a-long-list.md"), format!("# List\n\n{}", "One more line of the list.\n".repeat(400))).unwrap();
    fs::write(wiki.join("written-today.md"), "# Written today\n\nA short page.\n").unwrap();
    // No time to embed: a cycle embeds one document, and the next comes after the rest.
    let _room = caring_room(&library, &url, "0", "600");
    let began = std::time::Instant::now();
    while embedded(&library) == 0 {
        assert!(began.elapsed().as_secs() < 20, "the first cycle embeds a document");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(has_vector(&library, "written-today.md"), "the page written today is found by meaning after one cycle");
    drop(_room);
    let _room = caring_room(&library, &url, "0", "600");
    while embedded(&library) < 2 {
        assert!(began.elapsed().as_secs() < 40, "the second cycle embeds a document");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(has_vector(&library, "a-long-list.md"), "then the long page of today, before the pages that wait since last month");
}

#[test]
fn the_cycles_after_their_rest_embed_the_rest() {
    let url = embedder();
    let library = Library::new();
    let _room = caring_room(&library, &url, "0", "1");
    let began = std::time::Instant::now();
    while embedded(&library) < 3 {
        assert!(began.elapsed().as_secs() < 30, "every document has a vector a few rests later: {}", embedded(&library));
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

#[test]
fn a_picture_on_the_shelf_is_found_by_what_it_shows_and_other_media_by_name() {
    let url = embedder();
    let library = Library::new();
    let shelf = library.path().join("photos");
    fs::create_dir_all(shelf.join("trip")).unwrap();
    let png = |shows: &str| [b"\x89PNG\r\n\x1a\n\0".as_slice(), shows.as_bytes()].concat();
    fs::write(shelf.join("trip/IMG_1.png"), png("zebra")).unwrap();
    fs::write(shelf.join("trip/IMG_2.png"), png("parcel")).unwrap();
    // A personal paper is kept by its name: its picture never leaves the shelf.
    fs::write(shelf.join("trip/passport.png"), png("zebra")).unwrap();
    // A picture the server cannot open, and one in a format it is not sent, are found by name.
    fs::write(shelf.join("trip/IMG_3.png"), png("broken")).unwrap();
    fs::write(shelf.join("trip/IMG_4.heic"), b"\0\0\0\x18ftypheic zebra").unwrap();
    fs::write(shelf.join("trip/river-crossing.mp4"), b"\0\0\0\x18ftypmp42 zebra").unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true,"shelf_root":"photos"}}}).to_string(),
    )
    .unwrap();
    let cycle = |convert: Option<&str>| {
        let mut cmd = library.cmd(Some(&url), "fake-1");
        cmd.args(["librarian", "--iterations", "1", "--interval", "1"])
            .env("LIBRARY_SHELF_PICTURES", "png,heic")
            .env("LIBRARY_SHELF_NAMES", "mp4")
            .env("LIBRARY_SHELF_PRIVATE", "passport");
        if let Some(convert) = convert {
            cmd.env("LIBRARY_PICTURE_CMD", convert);
        }
        let rows = String::from_utf8(cmd.output().unwrap().stdout).unwrap();
        serde_json::from_str::<Value>(rows.lines().last().unwrap()).unwrap()
    };
    let row = cycle(None);
    let step = &row["steps"]["shelf_text"];
    assert_eq!((&step["pictures"], &step["names"], &step["private"], &step["left"]), (&json!(4), &json!(1), &json!(1), &json!(0)), "{row}");
    let vectors = &row["steps"]["vectors"];
    assert_eq!((&vectors["status"], &vectors["pictures"], &vectors["pictures_by_name"]), (&json!("ok"), &json!(2), &json!(2)), "{row}");
    let first = |place: &str| {
        let db = rusqlite::Connection::open(library.path().join("library.sqlite3")).unwrap();
        let bytes: Vec<u8> = db
            .query_row("SELECT vec FROM benedict_vectors WHERE path=?1", [place], |r| r.get(0))
            .unwrap_or_else(|e| panic!("{place}: {e}"));
        f32::from_le_bytes(bytes[..4].try_into().unwrap())
    };
    assert!(first("shelf:trip/IMG_1.png") > 0.9, "its vector is of the picture");
    for other in ["trip/IMG_2.png", "trip/passport.png", "trip/IMG_3.png", "trip/IMG_4.heic", "trip/river-crossing.mp4"] {
        assert!(first(&format!("shelf:{other}")) < 0.1, "{other}");
    }
    // Nothing is read or embedded again while the shelf stays as it is.
    let again = cycle(None);
    assert_eq!((&again["steps"]["shelf_text"]["pictures"], &again["steps"]["vectors"]["documents"]), (&json!(0), &json!(0)), "{again}");
    {
        let _room = common::Room::start(|| library.cmd(Some(&url), "fake-1"));
        let found = json_of(&library.run(Some(&url), &["search", "horse"]));
        assert!(paths(&found)[..2].contains(&"shelf:trip/IMG_1.png"), "{found}");
        let named = json_of(&library.run(Some(&url), &["search", "river crossing"]));
        assert_eq!(paths(&named)[0], "shelf:trip/river-crossing.mp4", "{named}");
    }
    // Another picture under the same name is embedded again; a command turns a format into one the server opens.
    fs::write(shelf.join("trip/IMG_2.png"), png("a zebra now")).unwrap();
    fs::write(shelf.join("trip/IMG_5.heic"), b"\0\0\0\x18ftypheic zebra").unwrap();
    let row = cycle(Some(r#"convert() { { printf '\211PNG\r\n\032\n'; cat "$1"; } > "$2"; }; convert"#));
    assert_eq!(row["steps"]["vectors"]["pictures"], 2, "{row}");
    assert!(first("shelf:trip/IMG_2.png") > 0.9 && first("shelf:trip/IMG_5.heic") > 0.9, "{row}");
}
