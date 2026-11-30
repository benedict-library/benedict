//! The number of results is the caller's choice: there is no upper limit that nobody measured.
mod common;
use serde_json::{Value, json};
use std::{fs, path::Path, process::{Command, Output}};

struct Library {
    dir: tempfile::TempDir,
}

impl Library {
    fn new() -> Self {
        let library = Library { dir: tempfile::tempdir().unwrap() };
        let wiki = library.path().join("wiki");
        fs::create_dir_all(&wiki).unwrap();
        for i in 0..120 {
            fs::write(wiki.join(format!("refund-{i}.md")), format!("# Refund note {i}\n\nRefunds take five days.\n")).unwrap();
        }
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
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.current_dir(self.path())
            .env("LIBRARY_PROJECT", "many")
            .env("LIBRARY_ROOM_SOCKET", common::socket(self.path()))
            .env_remove("LIBRARY_EMBED_URL")
            .env_remove("LIBRARY_DB")
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_DB_URL_FILE")
            .env_remove("LIBRARY_CONFIG");
        cmd
    }
    fn run(&self, args: &[&str]) -> Output {
        self.cmd().args(args).output().unwrap()
    }
}

#[test]
fn a_search_returns_as_many_results_as_asked_for() {
    let library = Library::new();
    assert!(library.run(&["index"]).status.success());
    let _room = common::Room::start(|| library.cmd());
    let out = library.run(&["search", "--top", "120", "refunds"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["hits"].as_array().unwrap().len(), 120);
    let none = library.run(&["search", "--top", "0", "refunds"]);
    assert_eq!(none.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&none.stderr).contains("at least 1"));
    fs::write(library.path().join("golden.jsonl"), json!({"q":"refunds","answer_doc":"refund-7.md"}).to_string()).unwrap();
    let out = library.run(&["evaluate", "--golden", "golden.jsonl", "--k", "120"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
