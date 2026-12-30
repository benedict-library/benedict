// One Benedict version: every crate, the newest CHANGELOG release and `benedict version` say the same number,
// so an adopter can tell which release is installed and read what changed since theirs.
use std::{fs, path::Path, process::Command};

fn crate_version(manifest: &Path) -> String {
    let text = fs::read_to_string(manifest).unwrap();
    let line = text
        .lines()
        .find(|l| l.starts_with("version = \""))
        .unwrap_or_else(|| panic!("{} has no version", manifest.display()));
    line.trim_start_matches("version = \"").trim_end_matches('"').to_string()
}

/// The changelog is published as it is written from 0.7.0 on: numbers of issues belong to the tracker of whoever fixed them.
#[test]
fn the_changelog_names_no_issue_number() {
    let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("CHANGELOG.md")).unwrap();
    let number = regex::Regex::new(r"\(#\d+|[\s,]#\d+").unwrap();
    let found: Vec<_> = text.lines().take_while(|l| !l.starts_with("## [0.6.0]")).filter(|l| number.is_match(l)).collect();
    assert!(found.is_empty(), "say it in the commit and the pull request instead:\n{}", found.join("\n"));
}

/// The notes of a release are the sections since the last published version: 0.7.10 tells what 0.7.1 to 0.7.10 changed.
#[cfg(unix)]
#[test]
fn release_notes_hold_every_section_since_the_last_published_version() {
    use std::io::Write;
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join(".github/release-notes.sh");
    let notes = |version: &str, last: &str| {
        let mut child = Command::new("bash")
            .args([script.to_str().unwrap(), version, last])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let text = "# Changelog\n\n## [Unreleased]\n\n## [0.7.10] - d\n\nten\n\n## [0.7.9] - d\n\nnine\n\n## [0.7.1] - d\n\none\n\n## [0.7.0] - d\n\nzero\n";
        child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    };
    assert_eq!(notes("0.7.10", "0.7.0"), "\nten\n\n## [0.7.9] - d\n\nnine\n\n## [0.7.1] - d\n\none\n\n");
    assert_eq!(notes("0.7.0", "0.6.0"), "\nzero\n");
    assert_eq!(notes("0.7.20", "0.7.10"), "", "a version without a section has no notes");
}

#[test]
fn every_crate_the_changelog_and_the_cli_name_one_version() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let version = env!("CARGO_PKG_VERSION");
    for dir in ["core", "courier", "verification/handoff"] {
        assert_eq!(crate_version(&repo.join(dir).join("Cargo.toml")), version, "{dir}/Cargo.toml");
        let lock = fs::read_to_string(repo.join(dir).join("Cargo.lock")).unwrap();
        let name = fs::read_to_string(repo.join(dir).join("Cargo.toml")).unwrap();
        let name = name.lines().find(|l| l.starts_with("name = \"")).unwrap();
        assert!(lock.contains(&format!("{name}\nversion = \"{version}\"")), "{dir}/Cargo.lock");
    }
    let changelog = fs::read_to_string(repo.join("CHANGELOG.md")).unwrap();
    let newest = changelog
        .lines()
        .find(|l| l.starts_with("## [") && !l.starts_with("## [Unreleased]"))
        .unwrap();
    assert!(newest.starts_with(&format!("## [{version}] - ")), "newest release in CHANGELOG.md: {newest}");
    // The one-line installers fetch this release, so their options and the programs they install agree.
    let sh = fs::read_to_string(repo.join("install.sh")).unwrap();
    assert!(sh.lines().any(|l| l == format!("release={version}")), "install.sh release=");
    let ps = fs::read_to_string(repo.join("install.ps1")).unwrap();
    assert!(ps.lines().any(|l| l == format!("$Release = '{version}'")), "install.ps1 $Release");
    let out = Command::new(env!("CARGO_BIN_EXE_benedict")).arg("version").output().unwrap();
    assert!(out.status.success());
    let printed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(printed["version"], version);
}
