//! A document asked for by its own name comes first, even when many documents use the words of that name more often
//! than it does itself.
mod common;
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn a_document_asked_for_by_its_own_name_comes_first() {
    let dir = tempfile::tempdir().unwrap();
    let wiki = dir.path().join("wiki");
    fs::create_dir_all(wiki.join("laws")).unwrap();
    let long = "Water the herbs in the morning and write down what grew. ".repeat(60);
    fs::write(wiki.join("laws/garden-rules.md"), format!("---\ntitle: 약초밭 원칙\n---\n\n{long}")).unwrap();
    for i in 0..30 {
        let text = "garden rules garden rules 약초밭 원칙을 따른다 약초밭 원칙";
        fs::write(wiki.join(format!("note-{i}.md")), format!("# Note {i}\n\n{text}\n")).unwrap();
    }
    fs::write(
        dir.path().join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
    )
    .unwrap();
    let cmd = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.current_dir(dir.path())
            .env("LIBRARY_PROJECT", "exact-name")
            .env("LIBRARY_ROOM_SOCKET", common::socket(dir.path()))
            .env_remove("LIBRARY_EMBED_URL")
            .env_remove("LIBRARY_DB")
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_DB_URL_FILE")
            .env_remove("LIBRARY_CONFIG");
        cmd
    };
    assert!(cmd().arg("index").status().unwrap().success());
    let _room = common::Room::start(cmd);
    let found = |question: &str| -> Vec<String> {
        let out = cmd().args(["search", "--json", "--top", "5", question]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        result["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap().to_owned()).collect()
    };
    let mut wrong = Vec::new();
    for question in ["garden-rules", "Garden Rules", "garden_rules", "약초밭 원칙"] {
        let paths = found(question);
        let once = paths.iter().filter(|p| *p == "laws/garden-rules.md").count() == 1;
        // Written with an underscore the name is one word, which no other document holds.
        let expected = if question.contains('_') { 1 } else { 5 };
        if paths.first().map(String::as_str) != Some("laws/garden-rules.md") || paths.len() != expected || !once {
            wrong.push(format!("{question}: {paths:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // Words that are more than the name keep the ranking by words.
    assert_ne!(found("garden rules note")[0], "laws/garden-rules.md");
}
