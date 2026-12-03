//! A receipt (an installation decision, a fetched web source) is filed by Benedict itself, also when semantic search
//! is on (LIBRARY_EMBED_URL) or rank learning is set up (.wiki-pending). Benedict starts no Python for it.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn call(dir: &Path, args: &[&str], input: &[u8]) -> Output {
    let app = dir.join("app");
    fs::create_dir_all(app.join("bin")).unwrap();
    let mark = dir.join("library.py.ran");
    fs::write(
        app.join("bin/library.py"),
        format!("open({:?}, 'w').write('ran')\nprint('{{}}')\n", mark.display().to_string()),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_benedict"))
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("BENEDICT_APP", &app)
        .env("LIBRARY_PROJECT", "research")
        .env("LIBRARY_DB", dir.join("events.sqlite"))
        .env("LIBRARY_CONFIG", dir.join("library.json"))
        // Nothing listens here; filing a receipt must not need the embedding server.
        .env("LIBRARY_EMBED_URL", "http://127.0.0.1:9")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn success(out: Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_receipt_is_filed_without_python_when_semantic_search_and_rank_learning_are_on() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    success(call(dir, &["init"], &[]));
    fs::create_dir_all(dir.join("wiki/.wiki-pending")).unwrap();
    let pick = json!({"step":"start","wiki_found":true,"choice":"wiki"}).to_string();
    let append = ["setup", "journal", "append", "--project", "research", "--buffer", "pending.json"];
    success(call(dir, &append, pick.as_bytes()));
    let buf = fs::read(dir.join("pending.json")).unwrap();
    let replayed = success(call(dir, &["setup", "journal", "replay"], &buf));
    assert!(!dir.join("library.py.ran").exists(), "Benedict started bin/library.py");
    let receipts = replayed["decisions"].as_array().unwrap();
    assert_eq!(receipts.len(), 1, "{replayed}");
    let page = fs::read_to_string(dir.join("wiki").join(receipts[0]["path"].as_str().unwrap())).unwrap();
    assert!(page.contains("어떤 자료로 시작할까요?"), "{page}");
}
