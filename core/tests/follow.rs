//! `benedict shelf follow NAME REPOSITORY`: a library someone shares is read as a shelf of this one, and the librarian
//! brings it up to date in each scheduled cycle. Nothing is ever written back.
mod common;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

struct Reader {
    dir: TempDir,
}

impl Reader {
    fn new() -> Reader {
        let r = Reader { dir: tempdir().unwrap() };
        fs::create_dir_all(r.home()).unwrap();
        fs::create_dir_all(r.source()).unwrap();
        r.git(&["init", "-q", "-b", "main"]);
        r.commit("wiki/entities/ferry.md", "# Ferry\nA quokka ferry crosses the lake.\n");
        assert!(r.benedict(&["init"]).status.success());
        r
    }
    fn home(&self) -> PathBuf {
        self.dir.path().join("library")
    }
    fn source(&self) -> PathBuf {
        self.dir.path().join("source")
    }
    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(self.source())
            .args(["-c", "user.name=Example", "-c", "user.email=example@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }
    fn commit(&self, name: &str, text: &str) {
        let path = self.source().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        self.git(&["add", "--all"]);
        self.git(&["commit", "-q", "-m", name]);
    }
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
        command
            .current_dir(self.home())
            .env("LIBRARY_CONFIG", self.home().join("library.json"))
            .env("LIBRARY_DB", self.home().join("records.sqlite"))
            .env("LIBRARY_ROOM_SOCKET", common::socket(self.dir.path()));
        for name in ["LIBRARY_DB_URL", "LIBRARY_DB_URL_FILE", "LIBRARY_PROJECT", "LIBRARY_EMBED_URL", "LIBRARY_INTAKE_CMD", "LIBRARY_INTAKE_DIR"] {
            command.env_remove(name);
        }
        command
    }
    fn benedict(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
    fn json(&self, args: &[&str]) -> Value {
        let out = self.benedict(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn follow(&self) {
        self.json(&["shelf", "follow", "ideas", self.source().to_str().unwrap()]);
    }
    /// One scheduled cycle: its row.
    fn cycle(&self) -> Value {
        let out = self.benedict(&["librarian"]);
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap()).unwrap()
    }
    fn found(&self, words: &str) -> Vec<String> {
        let found = self.json(&["search", words]);
        found["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap().to_owned()).collect()
    }
}

#[test]
fn a_followed_library_is_found_and_kept_up_to_date() {
    let r = Reader::new();
    let _room = common::Room::start(|| r.command());
    r.follow();
    assert_eq!(r.found("quokka ferry"), ["shelf:ideas/wiki/entities/ferry.md"], "found at once");
    assert!(r.json(&["read", "shelf:ideas/wiki/entities/ferry.md"])["text"].as_str().unwrap().contains("quokka"));

    // New and removed documents come with the next cycle, and no setting is needed for it.
    r.commit("wiki/entities/orchard.md", "# Orchard\nNumbat pears on the roof.\n");
    fs::remove_file(r.source().join("wiki/entities/ferry.md")).unwrap();
    r.git(&["commit", "-qam", "remove"]);
    let row = r.cycle();
    assert_eq!(row["steps"]["follow"]["ideas"]["status"], "ok", "{row}");
    assert_eq!(r.found("numbat pears"), ["shelf:ideas/wiki/entities/orchard.md"]);
    assert!(r.found("quokka ferry").is_empty());

    // The one who shares may write the history again to take something out of it.
    r.git(&["checkout", "-q", "--orphan", "again"]);
    r.commit("wiki/entities/tide.md", "# Tide\nThe bilby tide table.\n");
    r.git(&["branch", "-M", "again", "main"]);
    let row = r.cycle();
    assert_eq!(row["steps"]["follow"]["ideas"]["status"], "ok", "{row}");
    assert_eq!(r.found("bilby tide"), ["shelf:ideas/wiki/entities/tide.md"]);
}

#[test]
fn a_repository_that_does_not_answer_leaves_what_came_before() {
    let r = Reader::new();
    let _room = common::Room::start(|| r.command());
    r.follow();
    let away = r.dir.path().join("away");
    fs::rename(r.source(), &away).unwrap();
    let row = r.cycle();
    assert_eq!(row["steps"]["follow"]["ideas"]["status"], "failed", "{row}");
    assert_eq!(row["status"], "warning", "{row}");
    assert!(row["steps"]["index"].is_object(), "the rest of the cycle goes on: {row}");
    assert_eq!(r.found("quokka ferry"), ["shelf:ideas/wiki/entities/ferry.md"]);
    fs::rename(&away, r.source()).unwrap();
    assert_eq!(r.cycle()["steps"]["follow"]["ideas"]["status"], "ok");
}

#[test]
fn a_library_is_followed_once_and_leaves_with_its_shelf() {
    let r = Reader::new();
    let _room = common::Room::start(|| r.command());
    let own = r.dir.path().join("own");
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("note.md"), "# Note\nA wombat note.\n").unwrap();
    r.json(&["shelf", "add", "own", own.to_str().unwrap()]);
    r.follow();
    let again = r.benedict(&["shelf", "follow", "ideas", r.source().to_str().unwrap()]);
    assert_eq!(again.status.code(), Some(2));
    assert_eq!(r.found("quokka ferry"), ["shelf:ideas/wiki/entities/ferry.md"], "the refusal changes nothing");

    for bad in ["../out", ".hidden", "a/b", ""] {
        assert_eq!(r.benedict(&["shelf", "follow", bad, r.source().to_str().unwrap()]).status.code(), Some(2), "{bad}");
    }
    let login = r.benedict(&["shelf", "follow", "more", "https://me:Zebra-Quill-4417@example.com/a.git"]);
    let error = String::from_utf8_lossy(&login.stderr).into_owned();
    assert!(login.status.code() == Some(2) && error.contains("address") && !error.contains("Zebra"), "{error}");
    assert_eq!(r.benedict(&["shelf", "follow", "none", r.dir.path().join("own").to_str().unwrap()]).status.code(), Some(2));
    assert!(r.json(&["shelf", "list"])["shelves"]["none"].is_null());

    let folder = PathBuf::from(r.json(&["shelf", "list"])["shelves"]["ideas"].as_str().unwrap());
    assert!(folder.join("wiki/entities/ferry.md").is_file());
    r.json(&["shelf", "remove", "ideas"]);
    assert!(!folder.exists(), "the copy goes with the shelf");
    assert!(r.found("quokka ferry").is_empty());
    assert!(r.cycle()["steps"].get("follow").is_none());
    // A folder of the owner's own is only taken off the shelf.
    r.json(&["shelf", "remove", "own"]);
    assert!(Path::new(&own).join("note.md").is_file());
}
