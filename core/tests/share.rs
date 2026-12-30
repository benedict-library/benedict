//! `benedict share`: a library's pages go to a private git repository, and what must not leave the computer does not:
//! a page with a secret value or personal data is held back before git sees it, and a public repository is refused.
mod common;
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

// A made-up value: no service ever gave it out.
const SECRET: &str = "Zebra-Quill-4417-test";

struct Shared {
    dir: TempDir,
}

impl Shared {
    fn new() -> Shared {
        let dir = tempdir().unwrap();
        let shared = Shared { dir };
        fs::create_dir_all(shared.home()).unwrap();
        let out = shared.benedict(&["init", "--name", "Idea library"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        shared.git(shared.dir.path(), &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        shared.page("entities/ferry.md", "# Ferry\nA lantern ferry crosses the lake.\n");
        shared
    }
    fn home(&self) -> PathBuf {
        self.dir.path().join("library")
    }
    fn remote(&self) -> String {
        self.dir.path().join("remote.git").to_str().unwrap().to_owned()
    }
    fn page(&self, name: &str, text: &str) {
        let path = self.home().join("wiki").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn benedict(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
        command
            .current_dir(self.home())
            .env("LIBRARY_CONFIG", self.home().join("library.json"))
            .env("LIBRARY_DB", self.home().join("records.sqlite"))
            .env("LIBRARY_ROOM_SOCKET", common::socket(self.dir.path()))
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_DB_URL_FILE")
            .env_remove("LIBRARY_PROJECT")
            .env("LIBRARY_SHELF_PRIVATE", "diary")
            .env_remove("LIBRARY_SHELF_PRIVATE_EXCEPT")
            .args(args);
        command
    }
    fn share(&self, more: &[&str]) -> (Option<i32>, Value, String) {
        self.share_as(&["--scope", "wiki"], more)
    }
    fn share_as(&self, scope: &[&str], more: &[&str]) -> (Option<i32>, Value, String) {
        let remote = self.remote();
        let mut args = vec!["share", remote.as_str()];
        args.extend(scope);
        args.extend(more);
        let out = self.benedict(&args);
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!text.contains(SECRET), "the answer shows the value: {text}");
        let line = text.lines().find(|l| l.starts_with('{')).unwrap_or_else(|| panic!("no answer: {text}"));
        (out.status.code(), serde_json::from_str(line).unwrap(), text)
    }
    fn git(&self, at: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(at)
            .args(["-c", "user.name=Example", "-c", "user.email=example@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
    /// The pages of the repository now, and every text it ever held.
    fn pages(&self) -> Vec<String> {
        self.git(Path::new(&self.remote()), &["ls-tree", "-r", "--name-only", "main"]).lines().map(str::to_owned).collect()
    }
    fn history(&self) -> String {
        self.git(Path::new(&self.remote()), &["log", "-p", "--all"])
    }
}

#[test]
fn a_page_with_a_secret_value_stays_and_the_others_go() {
    let s = Shared::new();
    s.page("entities/kiosk.md", &format!("# Kiosk\n\nThe kiosk password={SECRET} opens the panel.\n"));
    s.page("entities/login.md", "# Login\nseen: eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJmZXJyeSJ9.c2lnbmF0dXJl\n");
    let (code, answer, _) = s.share(&[]);
    assert_eq!(answer["held"][1]["path"], "entities/login.md", "{answer}");
    fs::remove_file(s.home().join("wiki/entities/login.md")).unwrap();
    assert_eq!(code, Some(1), "held pages are not a success: {answer}");
    assert_eq!(answer["shared"], 1, "{answer}");
    assert_eq!(answer["held"][0]["path"], "entities/kiosk.md", "{answer}");
    assert_eq!(answer["held"][0]["why"][0], "secret", "{answer}");
    assert_eq!(answer["held"][0]["lines"][0], 3, "{answer}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md"]);
    assert!(!s.history().contains(SECRET));

    // A page shared before keeps its last clean text when a secret is written into it.
    s.page("entities/ferry.md", &format!("# Ferry\nA lantern ferry. token: {SECRET}\n"));
    let (code, answer, _) = s.share(&[]);
    assert_eq!((code, answer["held"].as_array().unwrap().len()), (Some(1), 2), "{answer}");
    assert!(!s.history().contains(SECRET));
    assert!(s.git(Path::new(&s.remote()), &["show", "main:wiki/entities/ferry.md"]).contains("crosses the lake"));

    // Written without the value, both go.
    s.page("entities/ferry.md", "# Ferry\nA lantern ferry.\n");
    s.page("entities/kiosk.md", "# Kiosk\nThe password is in the safe.\n");
    let (code, answer, _) = s.share(&[]);
    assert_eq!(code, Some(0), "{answer}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md", "wiki/entities/kiosk.md"]);
}

#[test]
fn personal_data_and_files_that_cannot_be_read_as_text_stay() {
    let s = Shared::new();
    s.page("entities/guest.md", "# Guest\n휴대폰 010-1234-5678\n");
    s.page("entities/010-1234-5678.md", "# Guest book\n");
    fs::write(s.home().join("wiki/entities/scan.md"), [0x25, 0x50, 0xff, 0xfe, 0x00]).unwrap();
    let (code, answer, text) = s.share(&[]);
    assert_eq!(code, Some(1), "{answer}");
    let held: Vec<_> = answer["held"].as_array().unwrap().iter().map(|h| h["why"][0].as_str().unwrap()).collect();
    assert_eq!(held, ["phone", "phone", "not text"], "{answer}");
    assert!(!text.contains("010-1234-5678"), "{text}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md"]);
}

#[test]
fn a_page_the_owner_allows_goes_until_it_changes() {
    let s = Shared::new();
    s.page("entities/desk.md", "# Desk\n대표 번호 010-1234-5678\n");
    assert_eq!(s.share(&[]).0, Some(1));
    let (code, answer, _) = s.share(&["--allow", "entities/desk.md"]);
    assert_eq!(code, Some(0), "{answer}");
    assert_eq!(s.share(&[]).0, Some(0), "it stays allowed as it was read");
    s.page("entities/desk.md", "# Desk\n대표 번호 010-1234-5678\n집 010-8765-4321\n");
    let (code, answer, _) = s.share(&[]);
    assert_eq!((code, &answer["held"][0]["path"]), (Some(1), &Value::from("entities/desk.md")), "{answer}");
    assert!(!s.history().contains("010-8765-4321"));
    let (code, answer, _) = s.share(&["--allow", "entities/none.md"]);
    assert_eq!(code, Some(2), "{answer}");
}

#[test]
fn a_look_before_sharing_sends_nothing() {
    let s = Shared::new();
    s.page("entities/kiosk.md", &format!("password={SECRET}\n"));
    let (code, answer, _) = s.share(&["--check"]);
    assert_eq!((code, &answer["sent"], &answer["shared"]), (Some(1), &Value::from(false), &Value::from(1)), "{answer}");
    assert_eq!(s.git(Path::new(&s.remote()), &["for-each-ref"]), "");
}

#[test]
fn a_deleted_page_leaves_and_someone_elses_commit_is_not_overwritten() {
    let s = Shared::new();
    s.page("entities/orchard.md", "# Orchard\nPear trees.\n");
    assert_eq!(s.share(&[]).0, Some(0));
    fs::remove_file(s.home().join("wiki/entities/orchard.md")).unwrap();
    let (code, answer, _) = s.share(&[]);
    assert_eq!((code, &answer["removed"]), (Some(0), &Value::from(1)), "{answer}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md"]);
    let before = s.git(Path::new(&s.remote()), &["rev-parse", "main"]);
    assert_eq!(s.share(&[]).0, Some(0), "nothing new is no failure");
    assert_eq!(s.git(Path::new(&s.remote()), &["rev-parse", "main"]), before, "and makes no commit");

    let other = s.dir.path().join("other");
    s.git(s.dir.path(), &["clone", "-q", &s.remote(), other.to_str().unwrap()]);
    fs::write(other.join("wiki/entities/ferry.md"), "# Ferry\nEdited by a colleague.\n").unwrap();
    s.git(&other, &["commit", "-qam", "edit"]);
    s.git(&other, &["push", "-q", "origin", "main"]);
    s.page("entities/ferry.md", "# Ferry\nA new text.\n");
    let (code, _, text) = s.share(&[]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("did not make"), "{text}");
    assert!(s.git(Path::new(&s.remote()), &["show", "main:wiki/entities/ferry.md"]).contains("colleague"));
}

/// Whoever shares is asked once: the first time everything is made ready and shown, and `--yes` sends it.
#[test]
fn the_first_share_is_shown_whole_and_sent_with_one_yes() {
    let s = Shared::new();
    s.page("entities/kiosk.md", &format!("password={SECRET}\n"));
    s.page("entities/cards.json", "{\"phone\": \"010-1234-5678\"}\n");
    fs::write(s.home().join("wiki/entities/map.png"), [0x89, 0x50, 0xff, 0x00]).unwrap();
    let (code, answer, _) = s.share_as(&[], &[]);
    assert_eq!((code, &answer["sent"], &answer["scope"]), (Some(1), &Value::from(false), &Value::from("wiki")), "{answer}");
    assert_eq!((answer["shared"].as_u64(), answer["held"].as_array().unwrap().len()), (Some(1), 1), "{answer}");
    assert_eq!(answer["files_left"], 2, "what is no document is not asked about: {answer}");
    assert!(answer["next"].as_str().unwrap().contains("--yes"), "{answer}");
    assert_eq!(s.git(Path::new(&s.remote()), &["for-each-ref"]), "");
    // Asked again it is still shown only: a look is no answer.
    assert_eq!(s.share_as(&[], &[]).1["sent"], false);

    let (code, answer, _) = s.share_as(&[], &["--yes"]);
    assert_eq!((code, &answer["sent"]), (Some(1), &Value::from(true)), "{answer}");
    assert!(answer["next"].is_null(), "{answer}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md"]);
    // From then on it goes without a word.
    s.page("entities/orchard.md", "# Orchard\nPear trees.\n");
    assert_eq!(s.share_as(&[], &[]).1["sent"], true);
    // A shelf added later does not widen what was agreed to.
    let shelf = s.dir.path().join("originals");
    fs::create_dir_all(&shelf).unwrap();
    fs::write(shelf.join("survey.md"), "# Survey\nTwelve riders asked for tea.\n").unwrap();
    assert!(s.benedict(&["shelf", "add", "notes", shelf.to_str().unwrap()]).status.success());
    assert_eq!(s.share_as(&[], &[]).1["scope"], "wiki");
    assert!(!s.history().contains("Twelve riders"));
}

/// Nobody is asked for a yes to what would be refused after it.
#[test]
fn a_repository_that_would_be_refused_is_refused_before_the_question() {
    let s = Shared::new();
    let out = s.benedict(&["share", &server("200 OK")]);
    assert!(out.status.code() == Some(2) && String::from_utf8_lossy(&out.stderr).contains("public"));
    let other = s.dir.path().join("other");
    s.git(s.dir.path(), &["clone", "-q", &s.remote(), other.to_str().unwrap()]);
    fs::write(other.join("README.md"), "# Hello\n").unwrap();
    s.git(&other, &["add", "-A"]);
    s.git(&other, &["commit", "-qm", "start"]);
    s.git(&other, &["push", "-q", "origin", "HEAD:main"]);
    let (code, answer, _) = s.share_as(&[], &[]);
    assert!(code == Some(2) && answer["error"].as_str().unwrap().contains("did not make"), "{answer}");
}

/// The shelf may come later: a library without one shares its pages and says so.
#[test]
fn originals_asked_for_without_a_shelf_do_not_stop_the_pages() {
    let s = Shared::new();
    let (code, answer, _) = s.share_as(&["--scope", "wiki+shelf"], &[]);
    assert_eq!((code, &answer["shelf"], &answer["sent"]), (Some(0), &Value::from("none"), &Value::from(true)), "{answer}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md"]);
}

/// What goes is the library's pages, or those and the originals. It is remembered for the repository.
#[test]
fn what_is_shared_is_chosen_first_and_remembered() {
    let s = Shared::new();
    let shelf = s.dir.path().join("originals");
    fs::create_dir_all(&shelf).unwrap();
    fs::write(shelf.join("survey.md"), "# Survey\nTwelve riders asked for tea.\n").unwrap();
    fs::write(shelf.join("access.txt"), format!("password={SECRET}\n")).unwrap();
    fs::write(shelf.join("map.pdf"), [0x25, 0x50, 0xff, 0x00]).unwrap();
    fs::write(shelf.join("diary.md"), "# Diary\nKept by name only.\n").unwrap();
    let out = s.benedict(&["shelf", "add", "notes", shelf.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // Not said, it is all a library with a shelf has, and it waits for a yes.
    let (code, answer, _) = s.share_as(&[], &[]);
    assert_eq!((code, &answer["scope"], &answer["sent"]), (Some(1), &Value::from("wiki+shelf"), &Value::from(false)), "{answer}");
    assert_eq!((&answer["shared"], &answer["originals"]), (&Value::from(2), &Value::from(1)), "{answer}");
    assert_eq!(s.git(Path::new(&s.remote()), &["for-each-ref"]), "");
    assert_eq!(s.share_as(&["--scope", "everything"], &[]).0, Some(2));

    let (code, answer, _) = s.share_as(&["--scope", "wiki"], &[]);
    assert_eq!((code, &answer["scope"]), (Some(0), &Value::from("wiki")), "{answer}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md"]);
    assert!(!s.history().contains("Twelve riders"));
    let (code, answer, _) = s.share_as(&[], &[]);
    assert_eq!((code, &answer["scope"]), (Some(0), &Value::from("wiki")), "remembered: {answer}");

    // The originals go only when it is said, under the same checks.
    let (code, answer, _) = s.share_as(&["--scope", "wiki+shelf"], &[]);
    assert_eq!(code, Some(1), "{answer}");
    assert_eq!(answer["held"][0]["path"], "shelf:notes/access.txt", "{answer}");
    assert_eq!(answer["originals_left"], 2, "{answer}");
    assert_eq!(s.pages(), ["shelf/notes/survey.md", "wiki/entities/ferry.md"]);
    assert!(!s.history().contains(SECRET));

    // Back to the pages alone: the originals leave the files.
    let (code, answer, _) = s.share_as(&["--scope", "wiki"], &[]);
    assert_eq!((code, &answer["removed"]), (Some(0), &Value::from(1)), "{answer}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md"]);
}

/// A shell that did not read the library's settings (an agent's own, a new window on Windows) has no such variable. What
/// is kept by name only stays all the same, and the answer says by which pattern.
#[test]
fn originals_kept_by_name_only_stay_when_only_the_settings_file_says_so() {
    let s = Shared::new();
    let shelf = s.dir.path().join("originals");
    fs::create_dir_all(&shelf).unwrap();
    fs::write(shelf.join("survey.md"), "# Survey\nTwelve riders asked for tea.\n").unwrap();
    fs::write(shelf.join("diary.md"), "# Diary\nKept by name only.\n").unwrap();
    assert!(s.benedict(&["shelf", "add", "notes", shelf.to_str().unwrap()]).status.success());
    let remote = s.remote();
    let share = || {
        let out = s.command(&["share", "--scope", "wiki+shelf", &remote]).env_remove("LIBRARY_SHELF_PRIVATE").output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        (out.status.code(), text)
    };
    let settings = s.home().join("settings.env");
    // A shell would read this one in its own way, so it is not guessed at (on Windows a line is a value as it stands).
    if cfg!(unix) {
        fs::write(&settings, "LIBRARY_SHELF_PRIVATE=di\\ary|x\n").unwrap();
        let (code, text) = share();
        assert!(code == Some(2) && text.contains("single quotes"), "{text}");
        assert_eq!(s.git(Path::new(&remote), &["for-each-ref"]), "", "nothing was sent");
    }
    fs::write(&settings, "# mine\nLIBRARY_SHELF_PRIVATE='(?i)DIARY'\n").unwrap();
    let (code, text) = share();
    let answer: Value = serde_json::from_str(text.lines().find(|l| l.starts_with('{')).unwrap()).unwrap();
    assert_eq!((code, &answer["kept_by_name"]), (Some(0), &Value::from("(?i)DIARY")), "{answer}");
    assert_eq!(s.pages(), ["shelf/notes/survey.md", "wiki/entities/ferry.md"]);
    assert!(!s.history().contains("Kept by name only"));
}

/// Someone else shared these with this library. They are not this library's to hand on.
#[test]
fn a_library_that_is_followed_is_not_shared_again() {
    let (theirs, s) = (Shared::new(), Shared::new());
    theirs.page("entities/lighthouse.md", "# Lighthouse\nA colleague's page.\n");
    assert_eq!(theirs.share(&[]).0, Some(0));
    let out = s.benedict(&["shelf", "follow", "ideas", &theirs.remote()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (code, answer, _) = s.share_as(&["--scope", "wiki+shelf"], &[]);
    assert_eq!(code, Some(0), "{answer}");
    assert_eq!(s.pages(), ["wiki/entities/ferry.md"]);
    assert!(!s.history().contains("colleague"));
}

/// Passwords as people write them in notes. The rules for records leave these; a document to share waits for its owner.
#[test]
fn passwords_as_people_write_them_are_held() {
    let s = Shared::new();
    let forms = [
        "| 비밀번호 | Abcd-1234-efgh |",
        "| password | Abcd-1234-efgh |",
        "password: Ab$cd1234!xy",
        "password: abc123",
        "비밀번호 Abcd1234efgh",
        "현관 비밀번호: 4417",
        "DB_PWD=abcd1234",
        "ID: admin / PW: abcd1234",
        "npm_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8",
        // Made up, and written in two parts: a server that looks for secrets in a push takes it for a real one.
        concat!("https://hooks.slack", ".com/services/T0A1B2C3D/B0A1B2C3D/a1b2c3d4e5f6a7b8c9d0e1f2"),
        "bot 1234567890:AAa1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e",
        "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nlQOYBGabcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKL\n=abcd\n-----END PGP PRIVATE KEY BLOCK-----",
    ];
    for (n, form) in forms.iter().enumerate() {
        s.page(&format!("entities/form-{n:02}.md"), &format!("# Form\n{form}\n"));
    }
    let talk = ["비밀번호는 12자 이상으로 정한다", "The password is in the safe.", "password: ${DB_PASSWORD_2}", "비밀번호 안내서 2024", "pwd /srv/site1", "password: required"];
    for (n, line) in talk.iter().enumerate() {
        s.page(&format!("entities/talk-{n}.md"), &format!("# Talk\n{line}\n"));
    }
    let (_, answer, _) = s.share(&["--check"]);
    let held: Vec<_> = answer["held"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap().to_owned()).collect();
    let want: Vec<_> = (0..forms.len()).map(|n| format!("entities/form-{n:02}.md")).collect();
    assert_eq!(held, want);
}

/// A web server that gives every request the same status.
fn server(status: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    format!("http://{address}/garden/ideas.git")
}

#[test]
fn a_repository_anyone_can_read_is_refused_and_so_is_one_that_cannot_be_checked() {
    let s = Shared::new();
    for (status, words) in [("200 OK", "public"), ("503 Service Unavailable", "could not tell"), ("403 Forbidden", "could not tell")] {
        let out = s.benedict(&["share", "--scope", "wiki", &server(status)]);
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(2), "{status}: {error}");
        assert!(error.contains(words), "{status}: {error}");
    }
    // One that asks for a login is private; what fails then is git, at the server that is none.
    let out = s.benedict(&["share", "--scope", "wiki", &server("401 Unauthorized")]);
    let error = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(2), "{error}");
    assert!(!error.contains("public") && !error.contains("could not tell"), "{error}");
    // A password in the address would be kept in the library's files.
    let out = s.benedict(&["share", "--scope", "wiki", &format!("https://me:{SECRET}@git.example.com/a.git")]);
    let error = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.code() == Some(2) && error.contains("address") && !error.contains(SECRET), "{error}");
}
