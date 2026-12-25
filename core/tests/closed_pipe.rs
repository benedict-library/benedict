//! A reader that closes standard output early (`| head`, a missing command in a pipe) must not make the
//! program fail: the rest of the output is dropped quietly.
use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::{Command, Output, Stdio},
    thread,
    time::Duration,
};

/// A stand-in gate that answers once, after `delay`.
fn slow_gate(delay: Duration) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
        thread::sleep(delay);
        let hits: Vec<_> = (0..50)
            .map(|i| json!({"path": format!("entities/p{i}.md"), "title": format!("Page {i}")}))
            .collect();
        let _ = writeln!(stream, "{}", json!({"library": "harbor", "hits": hits}));
    });
    address
}

/// Runs benedict against a gate-only registry with a reader that leaves before the answer comes.
fn closed_reader(args: &[&str]) -> Output {
    let temp = tempfile::tempdir().unwrap();
    let address = slow_gate(Duration::from_millis(300));
    let config = temp.path().join("library.json");
    // With a pass the client sends one request, the one this stand-in answers.
    let registry = json!({"version": 1, "libraries": {"harbor": {"name": "Harbor library", "gate": address, "token": "t"}}});
    fs::write(&config, registry.to_string()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_benedict"))
        .current_dir(temp.path())
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_ROOM_SOCKET")
        .env("LIBRARY_CONFIG", &config)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    child.wait_with_output().unwrap()
}

#[test]
fn search_through_a_gate_to_a_closed_reader_is_quiet() {
    for args in [
        &["search", "--library", "harbor", "refund"][..],
        &["search", "--library", "harbor", "--text", "refund"][..],
    ] {
        let out = closed_reader(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!err.contains("panicked"), "{args:?}: {err}");
        assert!(out.status.success(), "{args:?}: {:?} {err}", out.status);
    }
}
