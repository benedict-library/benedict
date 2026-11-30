//! A library with semantic search on (`LIBRARY_EMBED_URL`) or with the rank-learning folder
//! (`.wiki-pending`) keeps the same layers as any other: `save` stores one database record and
//! writes no wiki page, and `file --id` files that record. Neither needs the embedding server.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn cmd(data: &Path, semantic: bool) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_DB", data.join("records.sqlite"))
        .env("LIBRARY_PROJECT", "layers-with-semantic")
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_EMBED_URL")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_ROOM_SOCKET");
    if semantic {
        // Nothing listens here: saving and filing must not wait for an embedding server.
        cmd.env("LIBRARY_EMBED_URL", "http://127.0.0.1:9");
    }
    cmd
}

fn ok(data: &Path, semantic: bool, args: &[&str]) -> Value {
    let out = cmd(data, semantic).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn filings(data: &Path) -> usize {
    fs::read_dir(data.join("wiki/queries")).map_or(0, |dir| {
        dir.filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "md"))
            .count()
    })
}

#[test]
fn save_and_file_keep_their_layers_with_semantic_search_or_rank_learning() {
    for (semantic, rank_learning) in [(true, false), (false, true)] {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        ok(data, false, &["init", "--demo"]);
        if rank_learning {
            fs::create_dir_all(data.join("wiki/.wiki-pending")).unwrap();
        }
        let saved = ok(
            data,
            semantic,
            &[
                "save",
                "--refs",
                "entities/refund.md",
                "When may a fictional product be returned?",
                "Within 14 days when unused.",
            ],
        );
        assert_eq!(saved["kind"], "record", "semantic {semantic}, rank learning {rank_learning}: {saved}");
        assert!(saved.get("path").is_none(), "{saved}");
        assert_eq!(filings(data), 0, "save wrote a wiki page");
        let filed = ok(data, semantic, &["file", "--id", &saved["record_id"].to_string()]);
        assert_eq!(filed["saved"], true, "{filed}");
        assert_eq!(filings(data), 1, "file --id wrote no page");
    }
}
