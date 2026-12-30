// A snapshot restores every original byte, an existing archive is never overwritten, and a damaged archive never
// creates the restore target.
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn library(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_benedict"))
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", dir)
        .output()
        .unwrap()
}

fn success(out: Output) {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn archives_are_compatible_and_invalid_restore_never_creates_target() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    success(library(root, &["init", "--demo"]));
    let original = b"# title\r\nbody\r\n";
    fs::write(root.join("wiki").join("a b.md"), original).unwrap();
    success(library(root, &["backup", "snapshot", "--out", "rust.tar"]));
    success(library(
        root,
        &[
            "backup",
            "restore",
            "--archive",
            "rust.tar",
            "--target",
            "new-client",
        ],
    ));
    assert_eq!(fs::read(root.join("new-client/a b.md")).unwrap(), original);
    let old = fs::read(root.join("rust.tar")).unwrap();
    assert!(
        !library(root, &["backup", "snapshot", "--out", "rust.tar"])
            .status
            .success()
    );
    assert_eq!(fs::read(root.join("rust.tar")).unwrap(), old);
    let bad = root.join("bad");
    fs::create_dir(&bad).unwrap();
    success(
        Command::new("tar")
            .current_dir(&bad)
            .args(["xf", "../rust.tar"])
            .output()
            .unwrap(),
    );
    for field in ["files", "bundle_sha256"] {
        let manifest = fs::read(bad.join("manifest.json")).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        if field == "files" {
            value["files"]["a b.md"] = "mismatch".into();
        } else {
            value[field] = "mismatch".into();
        }
        fs::write(bad.join("manifest.json"), value.to_string()).unwrap();
        success(
            Command::new("tar")
                .current_dir(&bad)
                .args(["cf", "../bad.tar", "manifest.json", "wiki.bundle"])
                .output()
                .unwrap(),
        );
        assert!(
            !library(
                root,
                &[
                    "backup",
                    "restore",
                    "--archive",
                    "bad.tar",
                    "--target",
                    "rejected"
                ]
            )
            .status
            .success()
        );
        assert!(!root.join("rejected").exists());
        fs::write(bad.join("manifest.json"), manifest).unwrap();
    }
}

#[test]
fn a_folder_that_is_its_own_git_repository_is_left_to_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    success(library(root, &["init", "--demo"]));
    let laws = root.join("wiki/laws");
    fs::create_dir_all(&laws).unwrap();
    fs::write(laws.join("vision.md"), "# vision\n").unwrap();
    fs::write(root.join("wiki/.gitignore"), "/laws/\n").unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&laws).args(args).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@t", "add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "v"]);
    let out = library(root, &["backup", "snapshot", "--out", "s.tar"]);
    success(out);
}

/// How often a snapshot of `pages` pages runs Git, counted by a `git` that stands before the real one.
#[cfg(unix)]
fn git_runs(pages: usize) -> usize {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    success(library(root, &["init", "--demo"]));
    for n in 0..pages {
        fs::write(root.join(format!("wiki/page {n}.md")), format!("# {n}\r\n")).unwrap();
    }
    fs::write(root.join("wiki/two\nlines.md"), "# two lines\n").unwrap();
    let real = ["/usr/bin/git", "/bin/git"].into_iter().find(|p| Path::new(p).exists()).unwrap();
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("git"), format!("#!/bin/sh\necho run >> '{}'\nexec {real} \"$@\"\n", root.join("runs").display())).unwrap();
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_benedict"))
            .args(["backup", "snapshot", "--out", "s.tar"])
            .current_dir(root)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", root)
            .output()
            .unwrap(),
    );
    success(library(root, &["backup", "restore", "--archive", "s.tar", "--target", "back"]));
    assert_eq!(fs::read(root.join("back/two\nlines.md")).unwrap(), b"# two lines\n");
    assert_eq!(fs::read(root.join("back/page 1.md")).unwrap(), b"# 1\r\n");
    fs::read_to_string(root.join("runs")).unwrap().lines().count()
}

#[cfg(unix)]
#[test]
fn more_pages_do_not_run_git_more_often() {
    assert_eq!(git_runs(2), git_runs(40));
}

#[test]
fn an_ignored_page_is_refused_by_its_name() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    success(library(root, &["init", "--demo"]));
    fs::write(root.join("wiki/.gitignore"), "hidden.md\n").unwrap();
    fs::write(root.join("wiki/hidden.md"), "# hidden\n").unwrap();
    let out = library(root, &["backup", "snapshot", "--out", "s.tar"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("explicit decision: hidden.md"), "{out:?}");
    assert!(!root.join("s.tar").exists());
}
