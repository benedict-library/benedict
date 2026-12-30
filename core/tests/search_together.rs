//! The room answers searches side by side: one that waits, for the embedding server or a slow shelf, does not hold the others.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

/// An embedding server that, once `hold` is set, answers a question only when another has come too, or after a second
/// and a half. `most` is the largest number of questions it held at once.
fn embedder(hold: Arc<AtomicBool>, most: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let inside = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (hold, most, inside) = (hold.clone(), most.clone(), inside.clone());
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
                if hold.load(SeqCst) {
                    most.fetch_max(inside.fetch_add(1, SeqCst) + 1, SeqCst);
                    let until = Instant::now() + Duration::from_millis(1500);
                    while most.load(SeqCst) < 2 && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    inside.fetch_sub(1, SeqCst);
                }
                let n = request["input"].as_array().unwrap().len();
                let data: Vec<Value> = (0..n).map(|i| json!({"index": i, "embedding": [1.0, 0.0, 0.1]})).collect();
                let reply = json!({"data": data}).to_string();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len());
            });
        }
    });
    url
}

#[test]
fn two_searches_are_answered_side_by_side() {
    let (hold, most) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
    let url = embedder(hold.clone(), most.clone());
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("wiki")).unwrap();
    fs::write(dir.path().join("wiki/refunds.md"), "# Refunds\n\nRefunds take five days.\n").unwrap();
    fs::write(dir.path().join("wiki/shipping.md"), "# Shipping\n\nShipping takes two days.\n").unwrap();
    fs::write(
        dir.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
    )
    .unwrap();
    let cmd = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.current_dir(dir.path())
            .env("LIBRARY_PROJECT", "together")
            .env("LIBRARY_ROOM_SOCKET", common::socket(dir.path()))
            .env("LIBRARY_EMBED_MODEL", "fake-1")
            .env("LIBRARY_EMBED_URL", &url)
            .env_remove("LIBRARY_DB")
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_DB_URL_FILE")
            .env_remove("LIBRARY_CONFIG");
        cmd
    };
    let kept = cmd().args(["librarian", "--iterations", "1", "--interval", "1"]).output().unwrap();
    assert!(String::from_utf8_lossy(&kept.stdout).contains("\"index\""), "{}", String::from_utf8_lossy(&kept.stderr));
    let _room = common::Room::start(cmd);
    hold.store(true, SeqCst);
    let asked: Vec<_> = ["refunds", "shipping"]
        .map(|q| cmd().args(["search", "--json", q]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap())
        .into_iter()
        .collect();
    for child in asked {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let found: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(found["semantic"]["status"], "ok", "{found}");
        assert_eq!(found["hits"].as_array().unwrap().len(), 2, "{found}");
    }
    assert_eq!(most.load(SeqCst), 2, "the second search waited for the first to end");
}
