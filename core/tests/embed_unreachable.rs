//! When the embedding server cannot be reached (#174) the librarian goes on by words and says why, whatever its pace
//! records hold, and the room's ping tells whether the server can be reached from where the room runs.
mod common;
use serde_json::Value;
use std::{net::TcpListener, path::Path, process::Command};

fn make(base: &Path, embed: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .current_dir(base)
        .env("LIBRARY_CONFIG", base.join("library.json"))
        .env("LIBRARY_DB", base.join("evidence.sqlite"))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env("LIBRARY_EMBED_URL", embed)
        .env("LIBRARY_ROOM_SOCKET", common::socket(base));
    command
}

/// An address where nothing listens.
fn closed() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{address}")
}

#[test]
fn a_librarian_with_runaway_cut_records_goes_on_by_words() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let url = closed();
    assert!(make(base, &url).args(["init", "--demo"]).output().unwrap().status.success());
    let _room = common::Room::start(|| make(base, &url));
    assert!(make(base, &url).arg("index").output().unwrap().status.success());
    // What a library kept after days of an embedding server it could not reach: eleven cut records, the last
    // past what a wait can hold.
    let db = rusqlite::Connection::open(base.join("evidence.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS benedict_embed_pace (project TEXT NOT NULL, library TEXT NOT NULL,
            seq INTEGER NOT NULL, at TEXT NOT NULL, seconds_per_part REAL NOT NULL, cut INTEGER NOT NULL,
            PRIMARY KEY (project, library, seq)) WITHOUT ROWID;",
    )
    .unwrap();
    let key = {
        let reg: Value = serde_json::from_slice(&std::fs::read(base.join("library.json")).unwrap()).unwrap();
        reg["libraries"].as_object().unwrap().keys().next().unwrap().clone()
    };
    let mut pace = 50.7;
    for seq in 1..=11 {
        db.execute(
            "INSERT INTO benedict_embed_pace VALUES ('default', ?1, ?2, '2026-12-05T03:48:00Z', ?3, 1)",
            rusqlite::params![key, seq, pace],
        )
        .unwrap();
        pace *= 101.0;
    }
    drop(db);
    let out = make(base, &url).arg("librarian").output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_ne!(out.status.code(), Some(101), "{stderr}");
    let row: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {stderr}"));
    assert_eq!(row["steps"]["vectors"]["status"], "failed", "{row}");
    assert!(row["steps"]["vectors"]["error"].as_str().unwrap().contains("connect"), "{row}");
    assert!(row["steps"]["index"]["documents"].as_u64().unwrap() > 0, "{row}");
}

#[test]
fn ping_says_whether_the_embedding_server_can_be_reached() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let url = closed();
    assert!(make(base, &url).args(["init", "--demo"]).output().unwrap().status.success());
    let _room = common::Room::start(|| make(base, &url));
    let ping = |embed: &str| -> Value {
        let out = make(base, embed).args(["room", "ping", "--embedding", "check"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let away = ping(&url);
    assert_eq!(away["embedding"]["reachable"], false, "{away}");
    assert!(away["embedding"]["error"].as_str().is_some(), "{away}");
    assert!(away["embedding"]["note"].as_str().unwrap().contains("search goes by words"), "{away}");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = ping(&format!("http://{}", listener.local_addr().unwrap()));
    assert_eq!(here["embedding"]["reachable"], true, "{here}");
    // A plain ping does not touch the embedding server.
    let plain = make(base, &url).args(["room", "ping"]).output().unwrap();
    let plain: Value = serde_json::from_slice(&plain.stdout).unwrap();
    assert!(plain.get("embedding").is_none(), "{plain}");
}

