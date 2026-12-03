//! A library several people or agents use runs inside an operating-system sandbox: it may write only its own folder,
//! and the other libraries of the same account are hidden. Without the sandbox tool Benedict stops and says why
//! instead of running without the boundary.
#![cfg(any(target_os = "linux", target_os = "macos"))]
use std::{fs, path::Path, process::Command};

fn benedict(home: &Path, own: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env("LIBRARY_CONFIG", own.join("library.json"))
        .env_remove("LIBRARY_DB_URL");
    cmd
}

/// Two libraries of one account, both listed in the account's library list.
fn two(home: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let own = home.join("alpha");
    let other = home.join("central");
    for dir in [&own, &other] {
        fs::create_dir_all(dir.join("wiki")).unwrap();
        fs::write(dir.join("library.json"), r#"{"version":1,"libraries":{"x":{"name":"X","wiki_root":"wiki","central":true}}}"#).unwrap();
    }
    fs::write(other.join("wiki/secret.md"), "central only\n").unwrap();
    fs::create_dir_all(home.join(".config/benedict")).unwrap();
    fs::write(home.join(".config/benedict/libraries"), format!("{}\n{}\n", own.display(), other.display())).unwrap();
    (own, other)
}

fn has_bwrap() -> bool {
    if cfg!(target_os = "macos") {
        return Path::new("/usr/bin/sandbox-exec").exists();
    }
    Command::new("bwrap").args(["--ro-bind", "/", "/", "true"]).output().is_ok_and(|o| o.status.success())
}

#[cfg(target_os = "linux")]
#[test]
fn without_the_sandbox_tool_benedict_stops_and_says_why() {
    let temp = tempfile::tempdir().unwrap();
    let (own, _) = two(temp.path());
    let out = benedict(temp.path(), &own).env("PATH", "/nonexistent").args(["sandbox", "--", "/bin/true"]).output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("bwrap"), "{said}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_shared_room_refuses_to_start_without_the_sandbox_tool() {
    let temp = tempfile::tempdir().unwrap();
    let (own, _) = two(temp.path());
    let out = benedict(temp.path(), &own)
        .env("PATH", "/nonexistent")
        .env("LIBRARY_SHARED", "1")
        .env("LIBRARY_ROOM_SOCKET", own.join("rooms.sock"))
        .args(["room", "serve"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("bwrap"));
}

#[test]
fn inside_the_sandbox_only_the_own_library_is_writable_and_the_others_are_hidden() {
    if !has_bwrap() {
        eprintln!("skipped: bwrap is not usable here");
        return;
    }
    // Outside the user's temporary folder, which a sandbox on macOS leaves writable.
    let temp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let (own, other) = two(temp.path());
    let outside = temp.path().join("outside.txt");
    let script = format!(
        "cat {hidden} 2>/dev/null && echo READ-OTHER; echo x > {own}/w.txt && echo WROTE-OWN; echo x > {outside} 2>/dev/null && echo WROTE-OUTSIDE; true",
        hidden = other.join("wiki/secret.md").display(),
        own = own.display(),
        outside = outside.display()
    );
    let out = benedict(temp.path(), &own).args(["sandbox", "--", "sh", "-c", &script]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(said.contains("WROTE-OWN"), "{said}");
    assert!(!said.contains("READ-OTHER"), "{said}");
    // Outside the library nothing written stays: the rest is read-only and /tmp is the sandbox's own.
    assert!(own.join("w.txt").exists());
    assert!(!outside.exists());
    assert!(other.join("wiki/secret.md").exists());
}

