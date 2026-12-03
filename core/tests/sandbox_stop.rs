//! Stopping a shared library's room stops the program inside its sandbox too: nothing is left serving.
#![cfg(any(target_os = "linux", target_os = "macos"))]
use std::{
    fs,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn sandbox_usable() -> bool {
    if cfg!(target_os = "macos") {
        return std::path::Path::new("/usr/bin/sandbox-exec").exists();
    }
    Command::new("bwrap").args(["--ro-bind", "/", "/", "true"]).output().is_ok_and(|o| o.status.success())
}

#[test]
fn killing_a_shared_room_leaves_nothing_serving() {
    if !sandbox_usable() {
        eprintln!("skipped: no usable sandbox here");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let own = temp.path().join("alpha");
    fs::create_dir_all(own.join("wiki")).unwrap();
    fs::write(own.join("library.json"), r#"{"version":1,"libraries":{"x":{"name":"X","wiki_root":"wiki","central":true}}}"#).unwrap();
    let cmd = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_benedict"));
        c.env("HOME", temp.path())
            .env_remove("XDG_CONFIG_HOME")
            .env("LIBRARY_CONFIG", own.join("library.json"))
            .env("LIBRARY_DB", own.join("library.sqlite3"))
            .env("LIBRARY_ROOM_SOCKET", own.join("rooms.sock"))
            .env("LIBRARY_SHARED", "1")
            .env_remove("LIBRARY_DB_URL");
        c
    };
    let mut room = cmd().args(["room", "serve"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let started = Instant::now();
    while !cmd().args(["room", "ping"]).output().unwrap().status.success() {
        assert!(started.elapsed() < Duration::from_secs(10), "shared room did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    room.kill().unwrap();
    room.wait().unwrap();
    let stopped = Instant::now();
    while cmd().args(["room", "ping"]).output().unwrap().status.success() {
        assert!(stopped.elapsed() < Duration::from_secs(3), "the room inside the sandbox kept serving after its room was stopped");
        std::thread::sleep(Duration::from_millis(50));
    }
}
