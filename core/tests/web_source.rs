use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
};

/// A loopback server for the fixture pages, published under an ordinary public name. Debug builds of benedict
/// send that one name to the fixture (BENEDICT_TEST_WEB_HOST) and refuse every other address.
/// -> (origin, the BENEDICT_TEST_WEB_HOST value, requested paths)
fn serve(pages: &'static [(&'static str, u16, &'static str, &'static [u8])]) -> (String, String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let origin = format!("http://example.org:{}", addr.port());
    let host = format!("example.org={addr}");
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
            let (status, kind, body) = pages
                .iter()
                .find(|p| p.0 == path)
                .map(|p| (p.1, p.2, p.3))
                .unwrap_or((404, "text/plain", b"no such publication"));
            let location = if status == 302 { "Location: /public\r\n" } else { "" };
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{location}Connection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(body).unwrap();
        }
    });
    (origin, host, seen)
}

const HTML: &[u8] = b"<html><head><style>invisible-style</style><title>Exhibition</title></head><body><script>invisible-script</script><p>The exhibition opens at nine.</p></body></html>";
static PAGES: [(&str, u16, &str, &[u8]); 3] = [
    ("/public", 200, "text/plain", b"official published text"),
    ("/page", 200, "text/html", HTML),
    ("/moved", 302, "text/plain", b""),
];

fn run(base: &Path, host: &str, args: &[&str], expected: bool) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_benedict"))
        .args(args)
        .env("BENEDICT_TEST_WEB_HOST", host)
        .env("LIBRARY_DB", base.join("records.sqlite"))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_CONFIG")
        .env_remove("LIBRARY_ROOM_HOME")
        .current_dir(base)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), expected, "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice::<Value>(if expected { &out.stdout } else { &out.stderr })
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&out.stderr).into()))
}

#[test]
fn rust_fetch_files_a_receipt_and_keeps_user_words_local() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (origin, host, seen) = serve(&PAGES);
    run(base, &host, &["init"], true);
    let query = "official title";
    let url = format!("{origin}/public");
    let raw = "What is the official title? Leave the private handoff here.";
    let result = run(base, &host, &["web-source", "--question", raw, query, &url], true);
    assert_eq!(fs::read(result["original"].as_str().unwrap()).unwrap(), b"official published text");
    assert!(base.join("wiki").join(result["path"].as_str().unwrap()).exists());
    let id = result["record_id"].as_i64().unwrap().to_string();
    let r = run(base, &host, &["recall", "--library", "main", "--id", &id], true);
    assert_eq!(r["query"], query);
    assert_eq!(r["question"], raw);
    assert!(r["source"].as_str().unwrap().contains(result["sha256"].as_str().unwrap()));
    // Only the public terms and the URL went out; the user's own words stayed in the record.
    assert!(seen.lock().unwrap().iter().all(|p| !p.contains("handoff")));
    // A private-looking query is refused before anything is fetched.
    let before = seen.lock().unwrap().len();
    run(base, &host, &["web-source", "password=private", &url], false);
    assert_eq!(seen.lock().unwrap().len(), before);
}

#[test]
fn html_gets_a_reading_copy_and_redirects_are_checked() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let (origin, host, _) = serve(&PAGES);
    run(base, &host, &["init"], true);
    let page = run(base, &host, &["web-source", "exhibition hours", &format!("{origin}/page")], true);
    assert_eq!(fs::read(page["original"].as_str().unwrap()).unwrap(), HTML);
    let text = fs::read_to_string(page["read_path"].as_str().unwrap()).unwrap();
    assert!(text.contains("opens at nine") && !text.contains("invisible"));
    let moved = run(base, &host, &["web-source", "published text", &format!("{origin}/moved")], true);
    assert_eq!(fs::read(moved["original"].as_str().unwrap()).unwrap(), b"official published text");
    // Any other address is refused, so nothing in the test leaves the machine.
    run(base, &host, &["web-source", "published text", "http://example.net/x"], false);
}
