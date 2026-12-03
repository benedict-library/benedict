// Windows PowerShell 5.1 and Notepad write UTF-8 with a byte order mark (U+FEFF) at the start. The mark is not part
// of the page: the title still comes from the first heading, and search and read do not show it.
mod common;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_CONFIG")
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn run(data: &Path, args: &[&str]) -> Value {
    let out = cmd(data).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_byte_order_mark_is_not_part_of_the_page() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    run(data, &["init"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    let bytes = "\u{feff}# Imported page\r\nA page written by Windows PowerShell.\r\n".as_bytes();
    fs::write(data.join("wiki/entities/imported.md"), bytes).unwrap();
    run(data, &["index"]);
    let _room = common::Room::start(|| cmd(data));

    let found = run(data, &["search", "PowerShell"]);
    let hit = &found["hits"][0];
    assert_eq!(hit["path"], "entities/imported.md");
    assert_eq!(hit["title"], "Imported page");
    assert!(!hit["excerpt"].as_str().unwrap().contains('\u{feff}'), "{hit}");
    // The catalog matches titles, so the title word finds the page there.
    assert_eq!(run(data, &["search", "Imported"])["catalog"][0]["title"], "Imported page");

    let read = run(data, &["read", "entities/imported.md"]);
    assert_eq!(read["text"], "# Imported page\nA page written by Windows PowerShell.\n");
    // The hash still names the file as it is on disk, so a vector computed from the file keeps matching.
    assert_eq!(read["sha256"], format!("{:x}", Sha256::digest(bytes)));
}
