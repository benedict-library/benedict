//! The librarian writes the index to the database and the search room answers from memory.
//! Results are the same as the earlier JSON index gave; the fixture holds those results.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

struct Library {
    dir: tempfile::TempDir,
    project: &'static str,
}

impl Library {
    fn new() -> Self {
        Library {
            dir: tempfile::tempdir().unwrap(),
            project: "search-room",
        }
    }
    /// The 40-page wiki and 3-file shelf of the parity fixture.
    fn fixture() -> Self {
        let library = Library::new();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ranking");
        copy(&source.join("wiki"), &library.path().join("wiki"));
        copy(&source.join("shelf"), &library.path().join("shelf"));
        fs::write(
            library.path().join("library.json"),
            json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","shelf_root":"shelf","central":true}}})
                .to_string(),
        )
        .unwrap();
        library
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.current_dir(self.path())
            .env("LIBRARY_PROJECT", self.project)
            .env("LIBRARY_ROOM_SOCKET", common::socket(self.path()))
            .env_remove("LIBRARY_DB")
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_DB_URL_FILE")
            .env_remove("LIBRARY_CONFIG")
            .env_remove("LIBRARY_ROOM_HOME");
        cmd
    }
    fn call(&self, args: &[&str]) -> Output {
        self.cmd().args(args).output().unwrap()
    }
    fn ok(&self, args: &[&str]) -> Value {
        let out = self.call(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn room(&self) -> common::Room {
        common::Room::start(|| self.cmd())
    }
    fn database(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.path().join("library.sqlite3")).unwrap()
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn paths(result: &Value) -> Vec<String> {
    result["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap().to_owned())
        .collect()
}

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let state = dir.join(".library-state");
    let Ok(entries) = fs::read_dir(state) else {
        return Vec::new();
    };
    entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with("-index.json"))
        .collect()
}

fn expected() -> Value {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ranking/expected.json");
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

#[test]
fn indexing_writes_the_catalog_to_the_database_and_no_json_file() {
    let library = Library::fixture();
    let indexed = library.ok(&["index"]);
    assert_eq!(indexed["documents"], 43);
    assert_eq!(indexed["catalog"], 43);
    assert!(indexed["words"].as_u64().unwrap() > 0);
    assert!(json_files(library.path()).is_empty());
    let catalog: i64 = library
        .database()
        .query_row("SELECT count(*) FROM benedict_catalog WHERE project='search-room'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(catalog, 43);
    let text_columns: i64 = library
        .database()
        .query_row(
            "SELECT count(*) FROM pragma_table_info('benedict_catalog') WHERE name IN ('text','body')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(text_columns, 0, "the catalog holds no document text");
    // Nothing changed: the version stays and nothing is written again.
    let again = library.ok(&["index"]);
    assert_eq!(again["indexed_at"], indexed["indexed_at"]);
    assert_eq!(again["changed"], 0);
}

/// The hits without the marks the earlier index did not write (a filed answer, the answer citing a document).
fn ranking(hits: &Value) -> Value {
    let mut hits = hits.clone();
    for hit in hits.as_array_mut().into_iter().flatten() {
        if let Some(hit) = hit.as_object_mut() {
            hit.remove("filed");
            hit.remove("cited_by");
        }
    }
    hits
}

#[test]
fn the_room_ranks_as_the_earlier_json_index_did() {
    let expected = expected();
    let library = Library::fixture();
    library.ok(&["index"]);
    let _room = library.room();
    for (query, want) in expected["synthetic"].as_object().unwrap() {
        let got = library.ok(&["search", "--top", "10", query]);
        assert_eq!(ranking(&got["hits"]), want["hits"], "{query}");
        assert_eq!(got.get("hint").unwrap_or(&Value::Null), &want["hint"], "{query}");
    }
    let demo = Library::new();
    demo.ok(&["init", "--demo"]);
    let _demo_room = demo.room();
    for (query, want) in expected["demo"].as_object().unwrap() {
        let got = demo.ok(&["search", "--top", "10", query]);
        assert_eq!(ranking(&got["hits"]), want["hits"], "{query}");
        assert_eq!(got.get("hint").unwrap_or(&Value::Null), &want["hint"], "{query}");
    }
}

#[test]
fn the_catalog_lists_up_to_three_rows_apart_from_the_hits() {
    let expected = expected();
    let library = Library::fixture();
    library.ok(&["index"]);
    let _room = library.room();
    let one = library.ok(&["search", "--top", "1", "반품"]);
    assert_eq!(one["hits"].as_array().unwrap().len(), 1);
    let catalog = one["catalog"].as_array().unwrap();
    assert_eq!(catalog.len(), 3);
    for row in catalog {
        assert!(row["title"].is_string() && row["summary"].is_string() && row["path"].is_string());
    }
    // A title that holds the query word comes first.
    let titled = catalog[0]["title"].as_str().unwrap();
    assert!(titled.contains("반품"), "{titled}");
    assert_eq!(one["hits"][0], expected["synthetic"]["반품"]["hits"][0]);
}

#[test]
fn a_filed_answer_brings_the_page_it_names_and_says_it_is_filed() {
    let library = Library::new();
    let wiki = library.path().join("wiki");
    fs::create_dir_all(wiki.join("queries")).unwrap();
    fs::create_dir_all(wiki.join("entities")).unwrap();
    // The answer an agent filed holds the question's word; the page it was made from does not.
    let answer = "# why zanzibar

## 질문

why zanzibar

## 답변

a guess

## 검색 결과

spoken.md
";
    fs::write(wiki.join("queries/why.md"), answer).unwrap();
    fs::write(wiki.join("entities/spoken.md"), "# Spoken words

what was said in the meeting
").unwrap();
    fs::write(wiki.join("entities/other.md"), "# Other

zanzibar once
").unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
    )
    .unwrap();
    library.ok(&["index"]);
    let _room = library.room();
    let found = library.ok(&["search", "zanzibar"]);
    let hits = found["hits"].as_array().unwrap();
    let at = |path: &str| hits.iter().position(|h| h["path"] == path);
    let answer_at = at("queries/why.md").expect("the filed answer is a hit");
    assert_eq!(at("entities/spoken.md"), Some(answer_at + 1), "the page the answer names follows it: {found}");
    assert_eq!(hits[answer_at]["filed"], json!(true));
    assert_eq!(hits[answer_at + 1]["cited_by"], json!("queries/why.md"));
    assert!(hits[answer_at + 1].get("filed").is_none(), "a wiki page outside queries/ is not a filed answer");
}

#[test]
fn every_word_of_a_long_description_ranks_the_catalog_and_the_row_shows_its_start() {
    let library = Library::new();
    let wiki = library.path().join("wiki/entities");
    fs::create_dir_all(&wiki).unwrap();
    // The word is past the first 300 characters of title and description.
    let long = format!("{}zanzibar", "word ".repeat(80));
    fs::write(wiki.join("skill.md"), format!("---\ntitle: Skill\ndescription: {long}\n---\n\n# Skill\n\nbody\n")).unwrap();
    fs::write(wiki.join("other.md"), "# Other\n\nnothing here\n").unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
    )
    .unwrap();
    library.ok(&["index"]);
    let _room = library.room();
    let found = library.ok(&["search", "zanzibar"]);
    let rows = found["catalog"].as_array().unwrap();
    assert_eq!(rows.first().map(|r| &r["path"]), Some(&json!("entities/skill.md")), "{found}");
    assert_eq!(rows[0]["summary"].as_str().unwrap().chars().count(), 300, "{found}");
}

#[test]
fn cards_limit_the_catalog_to_pages_under_their_prefixes() {
    let library = Library::fixture();
    let config = |cards: Value| {
        let row = json!({"wiki_root":"wiki","shelf_root":"shelf","central":true,"cards":cards});
        fs::write(library.path().join("library.json"), json!({"version":1,"libraries":{"main":row}}).to_string()).unwrap();
    };
    config(json!("entities/policy-"));
    let refused = library.call(&["index"]);
    assert!(!refused.status.success());
    let said = [refused.stdout, refused.stderr].concat();
    assert!(String::from_utf8_lossy(&said).contains("cards must be a list of path prefixes"));
    config(json!(["entities/policy-", "concepts/policy-"]));
    library.ok(&["index"]);
    let _room = library.room();
    let one = library.ok(&["search", "--top", "1", "반품"]);
    let rows: Vec<&str> = one["catalog"].as_array().unwrap().iter().map(|r| r["path"].as_str().unwrap()).collect();
    assert!(!rows.is_empty());
    for path in &rows {
        assert!(path.starts_with("entities/policy-") || path.starts_with("concepts/policy-"), "{rows:?}");
    }
    assert_eq!(rows[0], "entities/policy-00.md", "a title that holds the query word still comes first");
    assert_eq!(one["hits"][0], expected()["synthetic"]["반품"]["hits"][0], "the hits are not limited");
}

#[test]
fn a_card_is_titled_by_its_front_matter_and_not_by_a_comment_in_its_code() {
    let library = Library::new();
    let wiki = library.path().join("wiki");
    fs::create_dir_all(&wiki).unwrap();
    // Neither card has a heading; each holds a shell comment in a code block.
    fs::write(
        wiki.join("c-beacon.md"),
        "---\ntitle: \"Harbor beacon\"\ndescription: \"Relay the beacon.\"\n---\n\n```bash\n# start the relay\n```\n",
    )
    .unwrap();
    fs::write(
        wiki.join("c-quay.md"),
        "---\ntitle: \"Quay notes\"\ndescription: \"Notes on the quay.\"\n---\n\n```bash\n# harbor beacon check\n```\n",
    )
    .unwrap();
    let row = json!({"wiki_root":"wiki","central":true,"cards":["c-"]});
    fs::write(library.path().join("library.json"), json!({"version":1,"libraries":{"main":row}}).to_string()).unwrap();
    library.ok(&["index"]);
    let _room = library.room();
    let found = library.ok(&["search", "harbor beacon"]);
    assert_eq!(found["catalog"][0]["path"], "c-beacon.md", "{found}");
    assert_eq!(found["catalog"][0]["title"], "Harbor beacon", "{found}");
    // A library indexed by an earlier release keeps that release's title until the page is written again: the next
    // index corrects it although the text did not change.
    rusqlite::Connection::open(library.path().join("library.sqlite3"))
        .unwrap()
        .execute("UPDATE benedict_catalog SET title='start the relay' WHERE path='c-beacon.md'", [])
        .unwrap();
    let again = library.ok(&["index"]);
    assert_eq!(again["changed"], 1, "{again}");
    let found = library.ok(&["search", "harbor beacon"]);
    assert_eq!(found["catalog"][0]["title"], "Harbor beacon", "{found}");
}

#[test]
fn a_changed_or_removed_document_shows_in_the_next_search() {
    let library = Library::fixture();
    library.ok(&["index"]);
    let _room = library.room();
    assert!(paths(&library.ok(&["search", "zebra"])).is_empty());
    let page = library.path().join("wiki/entities/policy-00.md");
    fs::write(&page, "# Zebra policy\n\nzebra crossings are free\n").unwrap();
    let changed = library.ok(&["index"]);
    assert_eq!(changed["changed"], 1);
    assert_eq!(paths(&library.ok(&["search", "zebra"])), ["entities/policy-00.md"]);
    fs::remove_file(&page).unwrap();
    let removed = library.ok(&["index"]);
    assert_eq!(removed["removed"], 1);
    assert_eq!(removed["documents"], 42);
    assert!(paths(&library.ok(&["search", "zebra"])).is_empty());
}

#[test]
fn an_index_with_nothing_changed_does_not_wait_for_the_database() {
    // The room records each search in the database. While the librarian reads every page it must
    // not hold the write lock, or those records wait and fail with "database is locked".
    let library = Library::fixture();
    library.ok(&["index"]);
    let db = library.database();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mut child = library.cmd().arg("index").stdout(Stdio::piped()).spawn().unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > until {
            child.kill().unwrap();
            child.wait().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    db.execute_batch("ROLLBACK").unwrap();
    assert!(status.expect("index waited for the write lock").success());
    let out: Value = serde_json::from_reader(child.stdout.take().unwrap()).unwrap();
    assert_eq!(out["changed"], 0);
}

#[test]
fn a_long_read_does_not_block_a_write() {
    // The librarian counts words and the room loads an index in long reads (about ten seconds each
    // on 31,000 pages). A write meanwhile, such as the room recording a search, must not wait for them.
    let library = Library::fixture();
    library.ok(&["index"]);
    let reader = library.database();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader.query_row("SELECT count(*) FROM benedict_terms", [], |r| r.get(0)).unwrap();
    fs::write(library.path().join("wiki/entities/policy-00.md"), "# Zebra\n\nzebra\n").unwrap();
    let mut child = library.cmd().arg("index").stdout(Stdio::piped()).spawn().unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > until {
            child.kill().unwrap();
            child.wait().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    reader.execute_batch("COMMIT").unwrap();
    assert!(status.expect("the write waited for the reader").success());
    let out: Value = serde_json::from_reader(child.stdout.take().unwrap()).unwrap();
    assert_eq!(out["changed"], 1);
}

#[test]
fn a_database_from_an_earlier_release_switches_to_wal_when_no_one_is_reading() {
    // An upgrade starts the room first, and it loads the index in a long read. Switching an earlier
    // database to WAL needs a moment without readers; until then writes work in the earlier mode.
    let library = Library::fixture();
    library.ok(&["index"]);
    let mode = |db: &rusqlite::Connection| -> String {
        db.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap()
    };
    let reader = library.database();
    let _: String = reader.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0)).unwrap();
    assert_eq!(mode(&reader), "delete");
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader.query_row("SELECT count(*) FROM benedict_terms", [], |r| r.get(0)).unwrap();
    fs::write(library.path().join("wiki/entities/policy-00.md"), "# Zebra\n\nzebra\n").unwrap();
    let mut child = library.cmd().arg("index").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // Hold the read longer than the ten-second busy timeout, as a large index load does.
    std::thread::sleep(Duration::from_secs(11));
    reader.execute_batch("COMMIT").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let indexed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(indexed["changed"], 1);
    fs::write(library.path().join("wiki/entities/policy-00.md"), "# Zebra\n\nzebra two\n").unwrap();
    library.ok(&["index"]);
    assert_eq!(mode(&library.database()), "wal");
}

#[test]
fn many_changed_pages_are_written_while_they_are_read() {
    // Past the number of changed pages kept in memory, the index writes pages as it reads them.
    let library = Library::new();
    let wiki = library.path().join("wiki");
    fs::create_dir_all(&wiki).unwrap();
    let pages = 2_100;
    let write = |word: &str| {
        for i in 0..pages {
            fs::write(wiki.join(format!("p{i}.md")), format!("# Page {i}\n\n{word}\n")).unwrap();
        }
    };
    write("first");
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
    )
    .unwrap();
    library.ok(&["index"]);
    write("second");
    let indexed = library.ok(&["index"]);
    assert_eq!(indexed["changed"], pages);
    assert_eq!(indexed["documents"], pages);
    let _room = library.room();
    // On a busy computer the room still loads this many pages when the first search comes, and says to ask again.
    while String::from_utf8_lossy(&library.call(&["search", "second"]).stderr).contains("still loading the index") {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(!paths(&library.ok(&["search", "second"])).is_empty());
    assert!(paths(&library.ok(&["search", "first"])).is_empty());
}

#[test]
fn without_the_room_search_fails_and_reads_no_files() {
    let library = Library::fixture();
    library.ok(&["index"]);
    let out = library.call(&["search", "반품"]);
    assert!(!out.status.success());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("search room not running"), "{error}");
    let out = library
        .cmd()
        .env_remove("LIBRARY_ROOM_SOCKET")
        .args(["search", "반품"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("search room not running"));
}

#[test]
fn a_changed_shelf_original_is_marked_and_the_librarian_indexes_it_without_waiting() {
    use std::io::{BufRead, BufReader};
    let library = Library::fixture();
    library.ok(&["index"]);
    let _room = library.room();
    assert_eq!(paths(&library.ok(&["search", "coupon"]))[0], "shelf:notes.md");
    // A librarian that would otherwise wait ten minutes for its second cycle.
    struct Stop(std::process::Child);
    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut librarian = Stop(
        library
            .cmd()
            .args(["librarian", "--iterations", "2", "--interval", "600"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut rows = BufReader::new(librarian.0.stdout.take().unwrap()).lines();
    rows.next().expect("the first cycle").unwrap();

    fs::write(library.path().join("shelf/notes.md"), "# Notes\n\ncoupon changed\n").unwrap();
    let found = library.ok(&["search", "coupon"]);
    let hit = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["path"] == "shelf:notes.md")
        .expect("the changed original stays in the results");
    assert_eq!(hit["changed"], true);
    assert!(hit["excerpt"].as_str().unwrap().contains("coupon changed"), "the excerpt is the text now");
    assert_eq!(found["stale"], json!(["shelf:notes.md"]));

    // The search left a request, so the next row comes at once and not after the interval.
    let asked = Instant::now();
    rows.next().expect("a cycle outside the schedule").unwrap();
    assert!(asked.elapsed() < Duration::from_secs(60), "the librarian waited for its interval");
    drop(librarian);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let found = library.ok(&["search", "coupon"]);
        if found.get("stale").is_none() {
            break;
        }
        assert!(Instant::now() < deadline, "the room still answers from the old index: {found}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn another_project_does_not_see_the_index() {
    let library = Library::fixture();
    library.ok(&["index"]);
    let other = Library {
        dir: tempfile::tempdir_in(library.path()).unwrap(),
        project: "another",
    };
    // The other project uses the same database and the same library key.
    let make = || {
        let mut cmd = library.cmd();
        cmd.env("LIBRARY_PROJECT", other.project)
            .env("LIBRARY_DB", library.path().join("library.sqlite3"))
            .env("LIBRARY_ROOM_SOCKET", common::socket(other.path()));
        cmd
    };
    let _room = common::Room::start(make);
    let out = make().args(["search", "반품"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("index missing"));
}

#[test]
fn the_librarian_removes_the_json_index_only_when_results_agree() {
    let library = Library::new();
    fs::create_dir_all(library.path().join("wiki")).unwrap();
    fs::write(library.path().join("wiki/alpha.md"), "# Alpha\n\nalpha beta\n").unwrap();
    fs::write(library.path().join("wiki/beta.md"), "# Beta\n\nbeta\n").unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
    )
    .unwrap();
    library.ok(&["index"]);
    let root = fs::canonicalize(library.path().join("wiki")).unwrap();
    let earlier = |alpha_count: u64| {
        json!({"version":1,"root":root,"shelf_root":null,"indexed_at":"2025-01-01T00:00:00+00:00",
            "documents":{"alpha.md":"# Alpha\n\nalpha beta\n","beta.md":"# Beta\n\nbeta\n"},
            "counts":{"alpha.md":{"alpha":alpha_count,"beta":1},"beta.md":{"beta":2}},
            "lengths":{"alpha.md":alpha_count + 1,"beta.md":2}})
    };
    let file = old_json(&library);
    fs::write(&file, earlier(5).to_string()).unwrap();
    let row = librarian_row(&library);
    assert_eq!(row["steps"]["index"]["json_index"]["removed"], false, "{row}");
    assert!(row["steps"]["index"]["json_index"]["index_mismatch"].as_array().is_some_and(|v| !v.is_empty()));
    assert!(file.exists());
    fs::write(&file, earlier(2).to_string()).unwrap();
    let row = librarian_row(&library);
    assert_eq!(row["steps"]["index"]["json_index"]["removed"], true, "{row}");
    assert!(!file.exists());
}

#[test]
fn pages_changed_since_the_json_index_are_left_out_of_the_comparison() {
    // The JSON file was written before alpha.md changed, gone.md was removed and delta.md was added.
    // Those pages shift every score, so only the pages both indexes hold the same are compared.
    let library = Library::new();
    fs::create_dir_all(library.path().join("wiki")).unwrap();
    fs::write(library.path().join("wiki/alpha.md"), "# Alpha\n\nalpha beta\n").unwrap();
    fs::write(library.path().join("wiki/beta.md"), "# Beta\n\nbeta\n").unwrap();
    fs::write(library.path().join("wiki/delta.md"), "# Delta\n\ndelta beta\n").unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
    )
    .unwrap();
    library.ok(&["index"]);
    let root = fs::canonicalize(library.path().join("wiki")).unwrap();
    let file = old_json(&library);
    let earlier = json!({"version":1,"root":root,"shelf_root":null,"indexed_at":"2025-01-01T00:00:00+00:00",
        "documents":{"alpha.md":"# Alpha\n\nalpha\n","beta.md":"# Beta\n\nbeta\n","gone.md":"# Gone\n\nbeta gone\n"},
        "counts":{"alpha.md":{"alpha":2},"beta.md":{"beta":2},"gone.md":{"beta":1,"gone":2}},
        "lengths":{"alpha.md":2,"beta.md":2,"gone.md":3}});
    fs::write(&file, earlier.to_string()).unwrap();
    let row = librarian_row(&library);
    let json_index = &row["steps"]["index"]["json_index"];
    assert_eq!(json_index["removed"], true, "{row}");
    assert_eq!(json_index["changed_since_json"], 3, "{row}");
    assert!(!file.exists());
}

/// The JSON index path of earlier releases, named from the registry path and key.
fn old_json(library: &Library) -> PathBuf {
    use sha2::{Digest, Sha256};
    let registry = fs::canonicalize(library.path().join("library.json")).unwrap();
    let hash = Sha256::digest(format!("{}\0main", registry.display()).as_bytes());
    library.path().join(".library-state").join(format!("{:.16}-index.json", format!("{hash:x}")))
}

/// One librarian cycle. Without a golden file it ends with status 1; its row holds the steps.
fn librarian_row(library: &Library) -> Value {
    let out = library.call(&["librarian", "--iterations", "1", "--interval", "1"]);
    let rows = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str::<Value>(rows.lines().last().unwrap()).unwrap()
}

#[test]
fn the_librarian_reads_a_pdf_on_the_shelf_and_search_finds_its_text() {
    let library = Library::fixture();
    let reader = library.path().join("reader.sh");
    fs::write(&reader, "#!/bin/sh\nprintf 'The harvest ledger, pages %s' \"$2\" > \"$3\"\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&reader, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(library.path().join("shelf/report.pdf"), b"%PDF-1.7\0binary").unwrap();
    fs::write(library.path().join("shelf/private-id.pdf"), b"%PDF-1.7\0binary").unwrap();
    let out = library
        .cmd()
        .args(["librarian", "--iterations", "1", "--interval", "1"])
        .env("BENEDICT_READER", &reader)
        .env("LIBRARY_SHELF_READ", "pdf")
        .env("LIBRARY_SHELF_PRIVATE", "private-")
        .output()
        .unwrap();
    let row: serde_json::Value = serde_json::from_slice(
        out.stdout.split(|b| *b == b'\n').find(|l: &&[u8]| !l.is_empty()).expect("a cycle row"),
    )
    .unwrap();
    let step = &row["steps"]["shelf_text"];
    assert_eq!(step["read"], 1, "{row}");
    assert_eq!(step["private"], 1, "{row}");
    assert_eq!(step["left"], 0, "{row}");
    let _room = library.room();
    let found = library.ok(&["search", "harvest ledger"]);
    let hit = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["path"] == "shelf:report.pdf")
        .unwrap_or_else(|| panic!("the read PDF is found: {found}"));
    assert!(hit.get("changed").is_none_or(|c| c == false), "{hit}");
    let named = library.ok(&["search", "private-id"]);
    assert!(
        named["hits"].as_array().unwrap().iter().any(|h| h["path"] == "shelf:private-id.pdf"),
        "a personal paper is found by its name: {named}"
    );
}

/// A room that took the changes in answers as one that loaded the index whole: written again, new and gone documents.
#[test]
fn a_room_that_takes_changes_in_answers_as_one_that_loaded_everything() {
    let library = Library::fixture();
    let page = |name: &str, text: &str| fs::write(library.path().join("wiki").join(name), text).unwrap();
    for i in 0..40 {
        page(&format!("bird-{i}.md"), &format!("# Bird {i}\n\nheron marsh {}\n", "reed ".repeat(i % 7 + 1)));
    }
    page("same.md", "# Same\n\nheron\n");
    fs::create_dir_all(library.path().join("wiki/other")).unwrap();
    page("other/same.md", "# Same elsewhere\n\nheron otter\n");
    library.ok(&["index"]);
    let asked = ["heron", "heron marsh reed", "otter", "두루미 논", "bird 3", "kingfisher", "same"];
    let answers = || -> Vec<Value> {
        let answer = |q: &&str| {
            let found = library.ok(&["search", "--top", "9", q]);
            json!({"hits": found["hits"], "catalog": found["catalog"]})
        };
        asked.iter().map(answer).collect()
    };
    let room = library.room();
    answers();
    page("bird-3.md", "# Kingfisher\n\nkingfisher river\n");
    page("bird-4.md", "# 두루미\n\n두루미가 논에 있다. heron\n");
    page("new.md", "# New\n\nheron marsh kingfisher otter\n");
    fs::remove_file(library.path().join("wiki/other/same.md")).unwrap();
    fs::remove_file(library.path().join("wiki/bird-9.md")).unwrap();
    library.ok(&["index"]);
    // The first search already finds what was written: it waits for the changes, not for a whole load.
    assert!(paths(&library.ok(&["search", "kingfisher"])).contains(&"new.md".to_owned()));
    page("bird-9.md", "# Back\n\nheron back again\n");
    page("new.md", "# New\n\nheron only\n");
    library.ok(&["index"]);
    let taken = answers();
    drop(room);
    let _room = library.room();
    let whole = answers();
    for ((q, taken), whole) in asked.iter().zip(&taken).zip(&whole) {
        assert_eq!(taken, whole, "{q}");
    }
}

/// What the readers could not read is counted by reason in the cycle's row, and the lock file an office program leaves
/// beside an open document (`~$name`) is not an original.
#[test]
fn the_cycle_says_how_many_originals_were_not_read_and_why_and_leaves_office_lock_files_out() {
    let library = Library::fixture();
    let reader = library.path().join("reader.sh");
    fs::write(
        &reader,
        "#!/bin/sh\ncase \"$(cat \"$1\")\" in *bomb*) echo '{\"code\":\"ZIP_BOMB\",\"error\":\"too large\"}' >&2; exit 2;; *locked*) echo '{\"code\":\"ENCRYPTED\",\"error\":\"password\"}' >&2; exit 2;; esac\nprintf 'read' > \"$3\"\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&reader, fs::Permissions::from_mode(0o755)).unwrap();
    }
    for (name, body) in [("one.docx", "bomb"), ("two.docx", "bomb"), ("three.docx", "locked"), ("four.docx", "fine"), ("~$four.docx", "bomb")] {
        fs::write(library.path().join("shelf").join(name), [body.as_bytes(), b"\0"].concat()).unwrap();
    }
    let cycle = || {
        let out = library
            .cmd()
            .args(["librarian", "--iterations", "1", "--interval", "1"])
            .env("BENEDICT_READER", &reader)
            .env("LIBRARY_SHELF_READ", "docx")
            .output()
            .unwrap();
        let row: Value = serde_json::from_slice(out.stdout.split(|b| *b == b'\n').find(|l: &&[u8]| !l.is_empty()).expect("a cycle row")).unwrap();
        row["steps"]["shelf_text"].clone()
    };
    let step = cycle();
    assert_eq!((&step["originals"], &step["read"], &step["failed"]), (&json!(4), &json!(1), &json!(3)), "{step}");
    assert_eq!(step["unread"], json!({"ZIP_BOMB": 2, "ENCRYPTED": 1}), "{step}");
    // They are not tried again at once, and the next cycle still says so.
    let step = cycle();
    assert_eq!((&step["failed"], &step["unread"]), (&json!(0), &json!({"ZIP_BOMB": 2, "ENCRYPTED": 1})), "{step}");
}

/// The pattern of what is kept by name only is a setting: when it changes, the originals already taken follow it in the
/// next cycle, although no file changed.
#[test]
fn originals_follow_the_private_pattern_when_it_changes() {
    let library = Library::fixture();
    let reader = library.path().join("reader.sh");
    fs::write(&reader, "#!/bin/sh\nprintf 'the text of an original' > \"$3\"\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&reader, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::create_dir_all(library.path().join("shelf/proofs")).unwrap();
    for name in ["contract-a.pdf", "proofs/contract-b.pdf", "proofs/bankbook.pdf"] {
        fs::write(library.path().join("shelf").join(name), b"%PDF-1.7\0binary").unwrap();
    }
    let cycle = |pattern: &str, except: &str| {
        let out = library
            .cmd()
            .args(["librarian", "--iterations", "1", "--interval", "1"])
            .env("BENEDICT_READER", &reader)
            .env("LIBRARY_SHELF_READ", "pdf")
            .env("LIBRARY_SHELF_PRIVATE", pattern)
            .env("LIBRARY_SHELF_PRIVATE_EXCEPT", except)
            .output()
            .unwrap();
        let row: Value = serde_json::from_slice(out.stdout.split(|b| *b == b'\n').find(|l: &&[u8]| !l.is_empty()).expect("a cycle row")).unwrap();
        let step = &row["steps"]["shelf_text"];
        (step["read"].as_u64().unwrap_or(99), step["private"].as_u64().unwrap_or(99))
    };
    assert_eq!(cycle("contract|proofs", ""), (0, 3));
    assert_eq!(cycle("contract|proofs", ""), (0, 0), "nothing is taken again while the pattern stays");
    assert_eq!(cycle("proofs", ""), (1, 0), "an original the pattern no longer covers is read");
    // The exception is about the file's own name: a folder that is private keeps its other papers so.
    assert_eq!(cycle("proofs", "contract"), (1, 0), "a named exception is read in a private folder");
    assert_eq!(cycle("contract|proofs", ""), (0, 2), "an original the pattern covers again is kept by name only");
    let db = rusqlite::Connection::open(library.path().join("library.sqlite3")).unwrap();
    let left: i64 = db.query_row("SELECT count(*) FROM benedict_shelf_text WHERE text<>''", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0, "and its text is gone");
}

/// Identity papers stay on the shelf for people: an agent that names their pages gets no word of them, by any reader and
/// whether or not its shell read the library's settings. Other originals kept by name only are read as before.
#[test]
fn a_closed_original_is_read_by_its_name_only() {
    let library = Library::fixture();
    let reader = library.path().join("reader.sh");
    fs::write(&reader, "#!/bin/sh\nprintf 'the text of an original' > \"$3\"\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&reader, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::create_dir_all(library.path().join("shelf/passport")).unwrap();
    for name in ["id-card.pdf", "id-card.jpg", "passport/scan1.png", "bankbook.pdf"] {
        fs::write(library.path().join("shelf").join(name), b"\x89binary\0").unwrap();
    }
    fs::write(library.path().join("shelf/id-card-rules.md"), "# Rules\n\nhow an id-card is kept\n").unwrap();
    let read = |path: &str, by_env: bool| -> Value {
        let mut command = library.cmd();
        command.args(["read", "--json", "--pages", "1-1", path]).env("BENEDICT_READER", &reader);
        command.env_remove("LIBRARY_SHELF_PRIVATE").env_remove("LIBRARY_SHELF_CLOSED");
        if by_env {
            command.env("LIBRARY_SHELF_PRIVATE", "bankbook").env("LIBRARY_SHELF_CLOSED", "id-card|passport");
        }
        let out = command.output().unwrap();
        assert!(out.status.success(), "{path}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert_eq!(read("shelf:id-card.pdf", false)["text"], "the text of an original", "nothing is closed unless set");
    let closed = |by_env: bool| {
        for path in ["shelf:id-card.pdf", "shelf:id-card.jpg", "shelf:passport/scan1.png"] {
            let row = read(path, by_env);
            assert_eq!((&row["path"], &row["closed"]), (&json!(path), &json!(true)), "{row}");
            assert!(row.get("text").is_none() && !row.to_string().contains("the text of an original"), "{row}");
            assert!(row["note"].as_str().unwrap().contains("name only"), "{row}");
        }
        assert_eq!(read("shelf:bankbook.pdf", by_env)["text"], "the text of an original");
        assert!(read("shelf:id-card-rules.md", by_env)["text"].as_str().unwrap().contains("how an id-card is kept"));
    };
    closed(true);
    fs::write(library.path().join("settings.env"), "LIBRARY_SHELF_CLOSED='id-card|passport'\n").unwrap();
    closed(false);

    // The librarian keeps them by name only too, and no exception opens them.
    let out = library
        .cmd()
        .args(["librarian", "--iterations", "1", "--interval", "1"])
        .env("BENEDICT_READER", &reader)
        .env("LIBRARY_SHELF_READ", "pdf")
        .env("LIBRARY_SHELF_PRIVATE_EXCEPT", "id-card")
        .env("LIBRARY_SHELF_CLOSED", "id-card|passport")
        .output()
        .unwrap();
    let row: Value = serde_json::from_slice(out.stdout.split(|b| *b == b'\n').find(|l: &&[u8]| !l.is_empty()).expect("a cycle row")).unwrap();
    let step = &row["steps"]["shelf_text"];
    assert_eq!((&step["read"], &step["private"]), (&json!(1), &json!(1)), "{row}");
}

/// An original just written is found without a walk over the shelf, under the path the librarian's cycle gives it.
#[test]
fn one_original_is_indexed_alone_and_the_next_cycle_does_not_list_it_twice() {
    let library = Library::fixture();
    let reader = library.path().join("reader.sh");
    fs::write(&reader, "#!/bin/sh\nprintf 'The harvest ledger, pages %s' \"$2\" > \"$3\"\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&reader, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let settings = |command: &mut std::process::Command| {
        command.env("BENEDICT_READER", &reader).env("LIBRARY_SHELF_READ", "pdf").env("LIBRARY_SHELF_PRIVATE", "private-");
    };
    let one = |path: &str| {
        let mut command = library.cmd();
        settings(&mut command);
        command.args(["index", "--original", path]).output().unwrap()
    };
    library.ok(&["index"]);
    let _room = library.room();
    fs::write(library.path().join("shelf/other.pdf"), b"%PDF-1.7\0binary").unwrap();
    fs::write(library.path().join("shelf/private-id.pdf"), b"%PDF-1.7\0binary").unwrap();
    fs::write(library.path().join("shelf/report.pdf"), b"%PDF-1.7\0binary").unwrap();

    let out = one("shelf:report.pdf");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let row: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(row["path"], "shelf:report.pdf", "{row}");
    assert_eq!(row["changed"], true, "{row}");
    let listed = |found: &Value, path: &str| found["hits"].as_array().unwrap().iter().filter(|h| h["path"] == path).count();
    let deadline = Instant::now() + Duration::from_secs(20);
    while listed(&library.ok(&["search", "harvest ledger"]), "shelf:report.pdf") == 0 {
        assert!(Instant::now() < deadline, "the room does not find the original");
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(listed(&library.ok(&["search", "harvest ledger"]), "shelf:other.pdf"), 0, "only the named original is read");

    // The same original again changes nothing; a personal paper is kept by its name; what is not there is refused.
    let row: Value = serde_json::from_slice(&one("report.pdf").stdout).unwrap();
    assert_eq!(row["changed"], false, "{row}");
    let row: Value = serde_json::from_slice(&one("shelf:private-id.pdf").stdout).unwrap();
    assert_eq!(row["status"], "private", "{row}");
    for wrong in ["shelf:gone.pdf", "shelf:../report.pdf", "shelf:note.exe"] {
        assert!(!one(wrong).status.success(), "{wrong}");
    }

    // One taken off the shelf is taken out of the index at once; another whose shelf does not open stays.
    fs::write(library.path().join("shelf/old.pdf"), b"%PDF-1.7\0binary").unwrap();
    assert!(one("shelf:old.pdf").status.success());
    assert_eq!(listed(&library.ok(&["search", "harvest ledger"]), "shelf:old.pdf"), 1);
    fs::remove_file(library.path().join("shelf/old.pdf")).unwrap();
    let row: Value = serde_json::from_slice(&one("shelf:old.pdf").stdout).unwrap();
    assert_eq!((&row["status"], &row["changed"]), (&json!("gone"), &json!(true)), "{row}");
    assert_eq!(listed(&library.ok(&["search", "harvest ledger"]), "shelf:old.pdf"), 0);
    assert!(!one("shelf:old.pdf").status.success(), "it is not there any more");
    fs::rename(library.path().join("shelf"), library.path().join("away")).unwrap();
    assert!(!one("shelf:report.pdf").status.success());
    fs::create_dir(library.path().join("shelf")).unwrap();
    assert!(!one("shelf:report.pdf").status.success(), "an empty shelf is a disk that is not there");
    fs::remove_dir(library.path().join("shelf")).unwrap();
    fs::rename(library.path().join("away"), library.path().join("shelf")).unwrap();
    assert_eq!(listed(&library.ok(&["search", "harvest ledger"]), "shelf:report.pdf"), 1);

    // The cycle finds it read already and lists it once.
    let mut command = library.cmd();
    settings(&mut command);
    let out = command.args(["librarian", "--iterations", "1", "--interval", "1"]).output().unwrap();
    let row: Value = serde_json::from_str(String::from_utf8(out.stdout).unwrap().lines().last().unwrap()).unwrap();
    assert_eq!(row["steps"]["shelf_text"]["read"], 1, "only the other original is new: {row}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while listed(&library.ok(&["search", "harvest ledger"]), "shelf:other.pdf") == 0 {
        assert!(Instant::now() < deadline, "the room does not find the other original");
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(listed(&library.ok(&["search", "harvest ledger"]), "shelf:report.pdf"), 1);
}

/// A librarian that would otherwise wait ten minutes for its second cycle, stopped when the test ends.
struct Librarian(std::process::Child);
impl Drop for Librarian {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn waiting_librarian(library: &Library, watch: &str) -> (Librarian, std::io::Lines<std::io::BufReader<std::process::ChildStdout>>) {
    use std::io::BufRead;
    let mut child = Librarian(
        library
            .cmd()
            .env("LIBRARY_WATCH_SECONDS", watch)
            .args(["librarian", "--iterations", "2", "--interval", "600"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut rows = std::io::BufReader::new(child.0.stdout.take().unwrap()).lines();
    rows.next().expect("the first cycle").unwrap();
    (child, rows)
}

#[test]
fn a_page_written_outside_benedict_is_indexed_without_waiting_for_the_schedule() {
    let library = Library::fixture();
    library.ok(&["index"]);
    let _room = library.room();
    let (_librarian, mut rows) = waiting_librarian(&library, "1");
    assert!(paths(&library.ok(&["search", "zebrafinch"])).is_empty());

    // Another tool writes a new page straight into the wiki folder.
    fs::create_dir_all(library.path().join("wiki/queries")).unwrap();
    fs::write(library.path().join("wiki/queries/zebra.md"), "# Zebra\n\nzebrafinch song\n").unwrap();
    let written = Instant::now();
    let row: Value = serde_json::from_str(&rows.next().expect("a cycle outside the schedule").unwrap()).unwrap();
    assert!(written.elapsed() < Duration::from_secs(60), "the librarian waited for its interval");
    assert_eq!(row["trigger"], "watch", "{row}");
    assert_eq!(row["steps"]["index"]["changed"], 1, "{row}");
    assert!(row["steps"].get("golden").is_none(), "a cycle the wiki starts leaves the golden questions to the schedule: {row}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !paths(&library.ok(&["search", "zebrafinch"])).contains(&"queries/zebra.md".to_owned()) {
        assert!(Instant::now() < deadline, "the room does not find the new page");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn a_request_from_the_command_line_starts_a_cycle_at_once() {
    let library = Library::fixture();
    library.ok(&["index"]);
    let _room = library.room();
    let (_librarian, mut rows) = waiting_librarian(&library, "0");
    fs::write(library.path().join("wiki/kiwi.md"), "# Kiwi\n\nkiwi\n").unwrap();
    assert_eq!(library.ok(&["librarian", "--request"]), json!({"requested":true}));
    let asked = Instant::now();
    let row: Value = serde_json::from_str(&rows.next().expect("a cycle outside the schedule").unwrap()).unwrap();
    assert!(asked.elapsed() < Duration::from_secs(60), "the librarian waited for its interval");
    assert_eq!(row["trigger"], "request", "{row}");
    assert_eq!(row["steps"]["index"]["changed"], 1, "{row}");
    let out = library.call(&["librarian", "--request", "--golden", "x"]);
    assert!(!out.status.success(), "--request takes no other options");
}


#[test]
fn a_shelf_original_with_the_text_of_a_wiki_page_is_one_document() {
    let library = Library::new();
    for dir in ["wiki", "shelf"] {
        fs::create_dir_all(library.path().join(dir)).unwrap();
    }
    fs::write(library.path().join("wiki/alpha.md"), "# Alpha\n\nquokka\n").unwrap();
    fs::write(library.path().join("shelf/alpha.md"), "# Alpha\n\nquokka\n").unwrap();
    fs::write(library.path().join("shelf/beta.md"), "# Beta\n\nquokka beta\n").unwrap();
    fs::write(
        library.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","shelf_root":"shelf","central":true}}}).to_string(),
    )
    .unwrap();
    library.ok(&["index"]);
    let _room = library.room();
    let mut found = paths(&library.ok(&["search", "quokka"]));
    found.sort();
    assert_eq!(found, ["alpha.md", "shelf:beta.md"]);
}
