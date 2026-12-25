//! A secret value a caller passes is not kept: neither in the database nor in the transcript files.
use std::{
    path::Path,
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};

// Made-up values: no service ever gave them out.
const HEX: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
const COMMIT: &str = "89abcdef0123456789abcdef0123456789abcdef";

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn benedict(dir: &Path, service: bool) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_benedict"));
    c.env("LIBRARY_DB", dir.join("library.sqlite3"))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_ROOM_SOCKET")
        .env("LIBRARY_PROJECT", "test");
    if service {
        c.env("LIBRARY_ROOM_SOCKET", dir.join("room.sock"));
    }
    c
}

fn ok(out: Output) {
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

/// Every byte the library keeps under its folder.
fn kept(dir: &Path) -> String {
    let mut all = String::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            all += &kept(&p);
        } else if p.is_file() {
            all += &String::from_utf8_lossy(&std::fs::read(&p).unwrap());
        }
    }
    all
}

fn fill(dir: &Path, service: bool) {
    let call = |args: &[&str]| ok(benedict(dir, service).args(args).output().unwrap());
    let header = format!("'curl' '-H' 'Authorization: token {HEX}' 'http://git/{COMMIT}'");
    // A courier run, and a run moved from a session's transcript, both arrive as work ran.
    call(&["work", "ran", "--session", "s1", "read an issue", &header, "0", "/tmp/out.txt", &format!("X-API-Key: {HEX}")]);
    // What the courier searches for before a run is kept as the search's words.
    call(&["record", "--room", "search", "--question", "read an issue", "--query", &header]);
    // The meeting room.
    let mut put = benedict(dir, service).args(["task", "put", "t1", "회신"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    std::io::Write::write_all(&mut put.stdin.take().unwrap(), format!("토큰은 `{HEX}`입니다").as_bytes()).unwrap();
    assert!(put.wait().unwrap().success());
}

#[test]
fn without_the_room_service() {
    let dir = tempfile::tempdir().unwrap();
    fill(dir.path(), false);
    let all = kept(dir.path());
    assert!(!all.contains(HEX), "a secret value was kept");
    assert!(all.contains(COMMIT), "a commit number stays");
}

#[test]
fn with_the_room_service_and_its_transcripts() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server(benedict(dir.path(), true).args(["room", "serve"]).spawn().unwrap());
    let start = Instant::now();
    while !benedict(dir.path(), true).args(["room", "ping"]).output().unwrap().status.success() {
        assert!(start.elapsed() < Duration::from_secs(5), "server did not become ready");
        std::thread::sleep(Duration::from_millis(15));
    }
    fill(dir.path(), true);
    ok(benedict(dir.path(), true)
        .args(["room", "append", "--room", "meeting", "--role", "user", "--text", &format!("비밀번호는 {HEX}")])
        .output()
        .unwrap());
    drop(server);
    let all = kept(dir.path());
    assert!(all.contains("\"role\""), "the transcripts were written: {}", all.len());
    assert!(!all.contains(HEX), "a secret value was kept");
    assert!(all.contains(COMMIT), "a commit number stays");
}
