// Benedict no longer starts the Python compatibility adapter (bin/library.py, bin/librarian.py) or the Python room
// synchronization (bin/room_sync.py with LIBRARY_ROOM_HOME). A request that only the adapter served says so instead.
// The stand-in app folder holds scripts that would leave a mark if Benedict started them.
mod common;
use std::{fs, path::Path, process::Command};

fn app(dir: &Path) -> std::path::PathBuf {
    let app = dir.join("app");
    fs::create_dir_all(app.join("bin")).unwrap();
    for script in ["library.py", "librarian.py", "evaluate.py", "room_sync.py"] {
        let mark = dir.join(format!("{script}.ran"));
        fs::write(
            app.join("bin").join(script),
            format!("open({:?}, 'w').write('ran')\nprint('{{}}')\n", mark.display().to_string()),
        )
        .unwrap();
    }
    app
}

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env("BENEDICT_APP", app(data))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_CONFIG")
        .env_remove("LIBRARY_EMBED_URL")
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn ran(data: &Path) -> Vec<String> {
    let mut marks: Vec<String> = fs::read_dir(data)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".ran"))
        .collect();
    marks.sort();
    marks
}

#[test]
fn a_librarian_option_of_the_python_room_host_is_refused_without_python() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    assert!(cmd(data).arg("init").status().unwrap().success());
    let out = cmd(data).args(["librarian", "--dry-run"]).output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Python compatibility adapter"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(ran(data).is_empty(), "{:?}", ran(data));
}

#[test]
fn a_registry_row_only_the_adapter_understood_is_refused_without_python() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    fs::create_dir_all(data.join("wiki")).unwrap();
    fs::write(
        data.join("library.json"),
        r#"{"version":1,"libraries":{"main":{"central":true,"name":"Main","wiki_root":"wiki","rooms":{"search":"old-search"}}}}"#,
    )
    .unwrap();
    let out = cmd(data).args(["search", "refund"]).output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("Python compatibility adapter") && said.contains("rooms"), "{said}");
    assert!(ran(data).is_empty(), "{:?}", ran(data));
}

#[test]
fn filing_a_page_does_not_start_the_python_room_synchronization() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    assert!(cmd(data).arg("init").status().unwrap().success());
    let db = data.join("library.sqlite3");
    let _room = common::Room::start(|| {
        let mut c = cmd(data);
        c.env("LIBRARY_DB", &db);
        c
    });
    let saved = cmd(data)
        .env("LIBRARY_DB", &db)
        .args(["save", "--refs", "https://example.org/a", "A question", "An answer"])
        .output()
        .unwrap();
    assert!(saved.status.success(), "{}", String::from_utf8_lossy(&saved.stderr));
    // Filing the record writes a wiki page, which indexes again; the Python rooms are not told.
    let out = cmd(data)
        .env("LIBRARY_DB", &db)
        .env("LIBRARY_ROOM_HOME", data.join("rooms"))
        .args(["file", "--id", "1"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(ran(data).is_empty(), "{:?}", ran(data));
}
