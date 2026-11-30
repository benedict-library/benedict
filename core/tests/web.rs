//! `benedict web`: the means is asked once, originals go to the shelf, the answer to the cabinet, and nothing leaves
//! the library when a rule says no. Runs offline: pages come from a loopback server that debug builds reach under
//! BENEDICT_TEST_WEB_HOST, and the means and writers are a small shell script.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{Arc, Mutex},
};
use tempfile::{TempDir, tempdir};

const QUESTION: &str = "When do the exhibition doors open?";
const SUMMARY: &str = "The public catalogue lists an opening time of nine for the exhibition.";
const HTML: &str = "<html><head><style>invisible-style</style><title>Exhibition</title></head><body><script>invisible-script</script><p>The exhibition opens at nine. The collection contains ninety different local maps.</p></body></html>";

fn page(path: &str) -> (u16, &'static str, Vec<u8>, Option<&'static str>) {
    match path {
        "/html" => (200, "text/html", HTML.into(), None),
        "/charset" => (200, "text/html", b"<meta charset='iso-8859-1'><p>caf\xe9</p>".to_vec(), None),
        "/thin" => (200, "text/html", b"<script>app()</script>".to_vec(), None),
        "/plain" => (200, "text/plain", b"public text".to_vec(), None),
        "/pdf" => (200, "application/pdf", b"%PDF-1.7 fixture".to_vec(), None),
        "/empty" => (200, "text/plain", Vec::new(), None),
        "/moved" => (302, "text/plain", Vec::new(), Some("/plain")),
        "/unavailable" => (302, "text/plain", Vec::new(), Some("https://example.invalid/withdrawn")),
        p if p.starts_with("/catalog-") => (200, "text/plain", p.as_bytes().to_vec(), None),
        _ => (404, "text/plain", b"no such publication".to_vec(), None),
    }
}

/// -> (base URL, BENEDICT_TEST_WEB_HOST value, requested paths)
fn serve() -> (String, String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap() == 0 || h == "\r\n" {
                    break;
                }
            }
            log.lock().unwrap().push(path.clone());
            let (status, kind, body, location) = page(&path);
            let location = location.map(|l| format!("Location: {l}\r\n")).unwrap_or_default();
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{location}Connection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    (format!("http://public.example:{}", addr.port()), format!("public.example={addr}"), seen)
}

const PROVIDER: &str = r#"#!/bin/sh
for a in "$@"; do printf '%s\037' "$a" >> "$PROVIDER_LOG"; done
printf '\036' >> "$PROVIDER_LOG"
case "$1" in
  find) cat "$FIXTURE_RESPONSE"; exit "$FIXTURE_EXIT" ;;
  file) echo '{"saved":true,"path":"queries/public-note.md"}' ;;
  legacy-file) echo '저장: queries/public-note.md' ;;
  *) exit 2 ;;
esac
"#;

struct Library {
    dir: TempDir,
    base: String,
    host: String,
    requests: Arc<Mutex<Vec<String>>>,
    question: String,
    now: String,
    configured: bool,
}

impl Library {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let provider = dir.path().join("provider.sh");
        fs::write(&provider, PROVIDER).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&provider, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let (base, host, requests) = serve();
        let lib = Library {
            dir,
            base,
            host,
            requests,
            question: QUESTION.into(),
            now: "2020-01-02T09:00:00".into(),
            configured: true,
        };
        assert!(lib.benedict(&["init"]).status.success());
        lib
    }
    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn provider(&self) -> String {
        self.path("provider.sh").display().to_string()
    }
    fn benedict(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.args(args)
            .current_dir(self.dir.path())
            .env("BENEDICT_TEST_WEB_HOST", &self.host)
            .env("BENEDICT_TEST_NOW", &self.now)
            .env("PROVIDER_LOG", self.path("provider.log"))
            .env("FIXTURE_RESPONSE", self.path("response.json"))
            .env("LIBRARY_DB", self.path("records.sqlite"))
            .env("LIBRARY_SEARCH_ENV", self.path("no-search.env"))
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_CONFIG")
            .env_remove("LIBRARY_ROOM_HOME")
            .env_remove("LIBRARY_EMBED_URL");
        if self.configured {
            cmd.env("LIBRARY_WEB_SEARCH_CMD", format!("{} find", self.provider()));
        } else {
            cmd.env_remove("LIBRARY_WEB_SEARCH_CMD");
        }
        cmd.output().unwrap()
    }
    fn rows(&self, file: &str) -> Vec<Value> {
        fs::read_to_string(self.path(file))
            .map(|t| t.lines().map(|l| serde_json::from_str(l).unwrap()).collect())
            .unwrap_or_default()
    }
    fn records(&self) -> Vec<Value> {
        self.rows("wiki/.web-shelf/200102.jsonl")
    }
    fn calls(&self) -> Vec<Vec<String>> {
        fs::read_to_string(self.path("provider.log"))
            .unwrap_or_default()
            .split('\u{1e}')
            .filter(|c| !c.is_empty())
            .map(|c| c.split('\u{1f}').filter(|a| !a.is_empty()).map(str::to_string).collect())
            .collect()
    }
}

fn out_check(out: Output, expected: i32) -> Output {
    assert_eq!(
        out.status.code(),
        Some(expected),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// The provider's exit code for the next `find` (it reads FIXTURE_EXIT).
fn with_exit(lib: &Library, response: &str, exit: &str, expected: i32) {
    fs::write(lib.path("response.json"), response).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.args(["web", "main", &lib.question])
        .current_dir(lib.dir.path())
        .env("BENEDICT_TEST_WEB_HOST", &lib.host)
        .env("BENEDICT_TEST_NOW", &lib.now)
        .env("PROVIDER_LOG", lib.path("provider.log"))
        .env("FIXTURE_RESPONSE", lib.path("response.json"))
        .env("FIXTURE_EXIT", exit)
        .env("LIBRARY_DB", lib.path("records.sqlite"))
        .env("LIBRARY_SEARCH_ENV", lib.path("no-search.env"))
        .env("LIBRARY_WEB_SEARCH_CMD", format!("{} find", lib.provider()))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_CONFIG")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_EMBED_URL");
    out_check(cmd.output().unwrap(), expected);
}

fn search(lib: &Library, paths: &[&str], expected: i32) {
    let sources: Vec<Value> = paths.iter().map(|p| json!({"url": format!("{}{p}", lib.base)})).collect();
    with_exit(lib, &json!({"summary": SUMMARY, "sources": sources}).to_string(), "0", expected);
}

#[test]
fn files_originals_and_reading_copies() {
    let lib = Library::new();
    search(&lib, &["/html", "/charset", "/thin", "/plain", "/pdf", "/empty", "/missing"], 0);
    let records = lib.records();
    let rec = &records[0];
    assert_eq!(rec["question"], QUESTION);
    assert_eq!(rec["summary"], SUMMARY);
    assert_eq!(rec["at"], "2020-01-02T09:00:00");
    let sources = rec["sources"].as_array().unwrap();
    let html = &sources[0];
    assert!(html["fetched_at"].is_string());
    assert_eq!(html["status"], 200);
    assert_eq!(html["bytes"], HTML.len());
    let original = Path::new(html["path"].as_str().unwrap());
    assert_eq!(fs::read(original).unwrap(), HTML.as_bytes());
    assert_eq!(
        fs::canonicalize(original.parent().unwrap()).unwrap(),
        fs::canonicalize(lib.path("wiki/.web-shelf/200102")).unwrap()
    );
    assert_eq!(original.file_stem().unwrap().to_str(), html["sha256"].as_str());
    let text = fs::read_to_string(html["text_path"].as_str().unwrap()).unwrap();
    assert!(text.contains("Exhibition") && text.contains("opens at nine"));
    assert!(!text.contains("invisible"));
    assert!(fs::read_to_string(sources[1]["text_path"].as_str().unwrap()).unwrap().contains("café"));
    assert_eq!(sources[2]["thin"], true);
    assert_eq!(sources[3]["text_path"], sources[3]["path"]);
    assert!(sources[4]["text_path"].is_null());
    for source in &sources[5..] {
        assert!(source.get("error").is_some());
        assert!(source.get("sha256").is_none());
    }
    let page = fs::read_to_string(lib.path("wiki").join(rec["page"].as_str().unwrap())).unwrap();
    assert!(page.contains(SUMMARY) && page.contains("원문과 대조하기 전"));
    assert!(page.contains(html["text_path"].as_str().unwrap()) && page.contains("HTTP 404"));
    assert_eq!(lib.calls()[0], vec!["find".to_string(), QUESTION.to_string()]);
}

#[test]
fn follows_permitted_redirects_marks_failures_and_reuses_identical_bytes() {
    let mut lib = Library::new();
    search(&lib, &["/moved", "/unavailable"], 0);
    let rec = &lib.records()[0];
    let src = &rec["sources"][0];
    assert!(src["url"].as_str().unwrap().ends_with("/moved"));
    assert!(src["final_url"].as_str().unwrap().ends_with("/plain"));
    assert_eq!(src["sha256"], "331c5bf69585b750aa7bdc8b8d961fe8ef42f97801c45081af027a75e4bd956c");
    let refused = &rec["sources"][1];
    assert!(refused["error"].as_str().unwrap().contains("넘겨준 주소 막음"));
    assert!(refused.get("path").is_none());
    assert!(!lib.requests.lock().unwrap().iter().any(|p| p.contains("withdrawn")));
    let first = PathBuf::from(src["path"].as_str().unwrap());
    let modified = fs::metadata(&first).unwrap().modified().unwrap();
    lib.question = "What is the public schedule?".into();
    search(&lib, &["/plain"], 0);
    assert_eq!(lib.records()[1]["sources"][0]["path"], src["path"]);
    assert_eq!(fs::metadata(&first).unwrap().modified().unwrap(), modified);
}

#[test]
fn retries_failures_and_reuses_only_successful_answers_from_today() {
    let mut lib = Library::new();
    with_exit(&lib, "unavailable", "7", 3);
    for response in ["invalid", r#"{"summary":"","sources":[]}"#, r#"{"summary":"summary","sources":[]}"#] {
        with_exit(&lib, response, "0", 3);
    }
    assert!(!lib.path("wiki/queries").exists() || fs::read_dir(lib.path("wiki/queries")).unwrap().count() == 0);
    search(&lib, &["/plain"], 0);
    search(&lib, &["/plain"], 0);
    assert_eq!(lib.calls().len(), 5);
    assert_eq!(lib.records().len(), 5);
    lib.now = "2020-01-03T09:00:00".into();
    search(&lib, &["/plain"], 0);
    assert_eq!(lib.calls().len(), 6);
    assert_eq!(lib.rows("wiki/.web-shelf/200103.jsonl").len(), 1);
}

#[test]
fn checks_disclosure_rules_and_settings_before_invoking_the_means() {
    let mut lib = Library::new();
    for q in [
        "sample@example.invalid",
        "password=fixture-value",
        "open ~/sample-notes",
        "reference to localhost",
        "postgresql://example.invalid/fixture",
        &"a".repeat(32),
        &"x".repeat(301),
    ] {
        lib.question = q.to_string();
        search(&lib, &["/html"], 2);
    }
    lib.configured = false;
    fs::write(lib.path("response.json"), "{}").unwrap();
    out_check(lib.benedict(&["web", "main", QUESTION]), 2);
    assert!(lib.calls().is_empty());
    assert!(!lib.path("wiki/.web-shelf").exists());
    assert!(lib.requests.lock().unwrap().is_empty());
}

#[test]
fn keeps_at_most_eight_distinct_sources() {
    let lib = Library::new();
    let mut paths = vec!["/plain".to_string(), "/plain".to_string()];
    paths.extend((0..12).map(|i| format!("/catalog-{i}")));
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    search(&lib, &refs, 0);
    let urls: std::collections::HashSet<String> = lib.records()[0]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["url"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(urls.len(), 8);
}

/// LIBRARY_WEB_CMD appends the library key and the search terms (core/tests/search_steps.rs checks that), so
/// `benedict web` is the whole setting; `--library KEY` is the same call.
#[test]
fn the_library_flag_names_the_same_library() {
    let lib = Library::new();
    fs::write(lib.path("response.json"), json!({"summary": SUMMARY, "sources": [{"url": format!("{}/plain", lib.base)}]}).to_string()).unwrap();
    let out = {
        let mut c = Command::new(env!("CARGO_BIN_EXE_benedict"));
        c.args(["web", "--library", "main", QUESTION])
            .current_dir(lib.dir.path())
            .env("BENEDICT_TEST_WEB_HOST", &lib.host)
            .env("BENEDICT_TEST_NOW", &lib.now)
            .env("PROVIDER_LOG", lib.path("provider.log"))
            .env("FIXTURE_RESPONSE", lib.path("response.json"))
            .env("FIXTURE_EXIT", "0")
            .env("LIBRARY_DB", lib.path("records.sqlite"))
            .env("LIBRARY_SEARCH_ENV", lib.path("no-search.env"))
            .env("LIBRARY_WEB_SEARCH_CMD", format!("{} find", lib.provider()))
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_CONFIG")
            .env_remove("LIBRARY_ROOM_HOME")
            .env_remove("LIBRARY_EMBED_URL");
        c.output().unwrap()
    };
    out_check(out, 0);
    assert_eq!(lib.records().len(), 1);
    assert_eq!(lib.calls()[0], vec!["find".to_string(), QUESTION.to_string()]);
}
