//! A room that keeps its library itself: what is written in the project is found without a command.
mod common;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .env("LIBRARY_CONFIG", home.join("library.json"))
        .env("LIBRARY_DB", home.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(home))
        .env("LIBRARY_CARE", "1")
        .env("LIBRARY_WATCH_SECONDS", "1")
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_EMBED_URL")
        .env_remove("LIBRARY_PROJECT");
    command
}
fn search(home: &Path, words: &str) -> String {
    let out = command(home).args(["search", words]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["hits"].to_string()
}
fn until(what: &str, mut is: impl FnMut() -> bool) {
    let began = Instant::now();
    while !is() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        thread::sleep(Duration::from_millis(200));
    }
}
fn git(dir: &Path, args: &[&str]) {
    assert!(Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success());
}

#[test]
fn what_is_written_changed_and_deleted_in_the_project_is_followed() {
    for with_git in [true, false] {
        let dir = tempdir().unwrap();
        let (home, project) = (dir.path().join("library"), dir.path().join("river-app"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(project.join("docs")).unwrap();
        fs::write(project.join("docs/storage.md"), "# Storage\nWe chose SQLite.\n").unwrap();
        if with_git {
            git(&project, &["init", "-q"]);
        }
        assert!(command(&home).args(["init", "--folder", project.to_str().unwrap()]).output().unwrap().status.success());
        let _room = common::Room::start(|| command(&home));
        assert!(search(&home, "SQLite").contains("storage.md"));
        // The room's first cycle is over before the changes, so it is the change that is followed.
        thread::sleep(Duration::from_secs(2));
        fs::write(project.join("docs/alerts.md"), "# Alerts\nAlerts go out by pigeon.\n").unwrap();
        until("a new document", || search(&home, "pigeon").contains("alerts.md"));
        fs::write(project.join("docs/storage.md"), "# Storage\nWe chose Postgres in the end.\n").unwrap();
        until("a changed document", || search(&home, "Postgres").contains("storage.md"));
        fs::remove_file(project.join("docs/alerts.md")).unwrap();
        until("a deleted document", || !search(&home, "pigeon").contains("alerts.md"));
    }
}

#[cfg(unix)]
#[test]
fn the_embedding_server_lives_as_long_as_the_room() {
    let dir = tempdir().unwrap();
    let home = dir.path();
    assert!(command(home).args(["init", "--demo"]).output().unwrap().status.success());
    let (alive, program, lines) = (home.join("alive"), home.join("server"), home.join("server.args"));
    fs::write(&program, "#!/bin/sh\necho $$ > \"$1\"\nexec sleep 300\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&lines, format!("{}\n{}\n", program.display(), alive.display())).unwrap();
    let room = common::Room::start(|| {
        let mut command = command(home);
        command.env("LIBRARY_EMBED_SERVER", &lines).env("LIBRARY_EMBED_URL", "http://127.0.0.1:9");
        command
    });
    until("the server starts with the room", || fs::read_to_string(&alive).is_ok_and(|s| s.ends_with('\n')));
    let pid = fs::read_to_string(&alive).unwrap().trim().to_owned();
    // A process that ended but was not reaped yet (a zombie, as under a container's first process that reaps nothing)
    // has ended: it is running only while kill -0 reaches it and /proc does not mark it Z.
    let running = || {
        let reached = Command::new("kill").args(["-0", &pid]).output().unwrap().status.success();
        let zombie = fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.rsplit(')').next().is_some_and(|r| r.trim_start().starts_with('Z')));
        reached && !zombie
    };
    assert!(running());
    // Dropped, the room is killed without a chance to clean up.
    drop(room);
    until("the server ends with the room", || !running());
}

