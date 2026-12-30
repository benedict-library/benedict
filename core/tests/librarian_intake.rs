//! Bringing outside sources in: the operator names a command (`LIBRARY_INTAKE_CMD`) and the librarian runs it in each
//! scheduled cycle with the library key and the intake folder of the shelf. What it writes there is indexed in the same
//! cycle as `shelf:intake/...`. A command that fails is recorded as failed and runs again in the next cycle.
mod common;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .env("LIBRARY_CONFIG", home.join("library.json"))
        .env("LIBRARY_DB", home.join("records.sqlite"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(home))
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_EMBED_URL")
        .env_remove("LIBRARY_PROJECT")
        .env_remove("LIBRARY_INTAKE_CMD")
        .env_remove("LIBRARY_INTAKE_DIR")
        .env_remove("LIBRARY_INTAKE_TIMEOUT");
    command
}

fn rows(out: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn the_librarian_runs_the_intake_command_and_indexes_what_it_wrote_in_the_same_cycle() {
    let dir = tempdir().unwrap();
    let (home, project) = (dir.path().join("library"), dir.path().join("originals"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(project.join("docs")).unwrap();
    fs::write(project.join("docs/plan.md"), "# Plan\nThe garden plan.\n").unwrap();
    let out = command(&home).args(["init", "--folder", project.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let _room = common::Room::start(|| command(&home));

    // Without a command there is no intake step.
    let plain = command(&home).args(["librarian"]).output().unwrap();
    assert!(rows(&plain)[0]["steps"].get("intake").is_none(), "{:?}", rows(&plain));

    // The command receives the library key and the intake folder, and writes its files there.
    let script = dir.path().join("intake.sh");
    fs::write(&script, "printf '# Harbour ledger\\nQuokka crates arrived for %s.\\n' \"$1\" > \"$2/ledger.md\"\n").unwrap();
    let out = command(&home)
        .env("LIBRARY_INTAKE_CMD", format!("sh '{}'", script.display()))
        .args(["librarian"])
        .output()
        .unwrap();
    let row = &rows(&out)[0];
    let intake = &row["steps"]["intake"];
    assert_eq!(intake["exit_code"], 0, "{row}");
    assert_eq!(intake["dir"], project.join("intake").to_str().unwrap(), "{row}");
    assert!(fs::read_to_string(project.join("intake/ledger.md")).unwrap().contains("Quokka"));
    // The same cycle indexed it.
    let found = command(&home).args(["search", "Quokka harbour ledger"]).output().unwrap();
    let found: Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(found["hits"][0]["path"], "shelf:intake/ledger.md", "{found}");

    // A command that fails is a failed step of a cycle that goes on, and the next cycle runs it again.
    let count = dir.path().join("count");
    let failing = dir.path().join("fail.sh");
    fs::write(&failing, format!("echo run >> '{}'; echo no mailbox >&2; exit 3\n", count.display())).unwrap();
    let out = command(&home)
        .env("LIBRARY_INTAKE_CMD", format!("sh '{}'", failing.display()))
        .args(["librarian", "--iterations", "2", "--interval", "0.001"])
        .output()
        .unwrap();
    let cycles = rows(&out);
    assert_eq!(cycles.len(), 2, "{cycles:?}");
    for row in &cycles {
        assert_eq!(row["steps"]["intake"]["exit_code"], 3, "{row}");
        assert_eq!(row["steps"]["intake"]["status"], "failed", "{row}");
        assert_eq!(row["steps"]["intake"]["error"], "no mailbox", "{row}");
        assert_eq!(row["status"], "warning", "{row}");
        assert!(row["steps"]["index"].is_object(), "the rest of the cycle goes on: {row}");
    }
    assert_eq!(fs::read_to_string(&count).unwrap().lines().count(), 2);

    // The intake folder is a folder inside the shelf.
    for bad in ["../outside", "/tmp/x", "a/../../outside"] {
        let out = command(&home)
            .env("LIBRARY_INTAKE_CMD", format!("sh '{}'", script.display()))
            .env("LIBRARY_INTAKE_DIR", bad)
            .args(["librarian"])
            .output()
            .unwrap();
        let row = &rows(&out)[0];
        assert_eq!(row["steps"]["intake"]["status"], "failed", "{bad}: {row}");
        assert!(row["steps"]["intake"]["error"].as_str().unwrap().contains("LIBRARY_INTAKE_DIR"), "{bad}: {row}");
    }
    assert!(!dir.path().join("outside").exists());
}

/// A shelf that follows a git repository: the intake folder is the library's own clone and the intake command pulls it.
/// What the repository gained is found after the same cycle. A clone that was changed by hand is not merged or
/// overwritten: the cycle says so and leaves it as it is.
#[test]
fn a_clone_as_the_intake_folder_follows_its_repository() {
    let dir = tempdir().unwrap();
    let (home, originals) = (dir.path().join("library"), dir.path().join("originals"));
    let (source, clone) = (dir.path().join("source"), originals.join("handbook"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&originals).unwrap();
    fs::create_dir_all(&source).unwrap();
    let git = |at: &Path, args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(at)
            .args(["-c", "user.name=Example", "-c", "user.email=example@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let commit = |at: &Path, name: &str, text: &str| {
        fs::write(at.join(name), text).unwrap();
        git(at, &["add", name]);
        git(at, &["commit", "-q", "-m", name]);
    };
    git(&source, &["init", "-q", "-b", "main"]);
    commit(&source, "opening.md", "# Opening\nThe bakery opens at seven.\n");
    git(dir.path(), &["clone", "-q", source.to_str().unwrap(), clone.to_str().unwrap()]);
    let out = command(&home).args(["init", "--folder", originals.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let _room = common::Room::start(|| command(&home));
    // The command line of docs/portability.md.
    let cycle = || {
        let out = command(&home)
            .env("LIBRARY_INTAKE_CMD", r#"sh -c 'git -C "$2" pull --quiet --ff-only' intake"#)
            .env("LIBRARY_INTAKE_DIR", "handbook")
            .args(["librarian"])
            .output()
            .unwrap();
        rows(&out).remove(0)
    };

    commit(&source, "delivery.md", "# Delivery\nQuokka flour arrives on Tuesday.\n");
    let row = cycle();
    assert_eq!(row["steps"]["intake"]["status"], "ok", "{row}");
    let found = command(&home).args(["search", "Quokka flour delivery"]).output().unwrap();
    let found: Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(found["hits"][0]["path"], "shelf:handbook/delivery.md", "{found}");

    // Both sides moved on: nothing is merged, and the cycle tells it.
    commit(&clone, "note.md", "# Note\nWritten in the clone.\n");
    commit(&source, "closing.md", "# Closing\nThe bakery closes at six.\n");
    let before = git(&clone, &["rev-parse", "HEAD"]);
    let row = cycle();
    assert_eq!(row["steps"]["intake"]["status"], "failed", "{row}");
    assert_eq!(row["status"], "warning", "{row}");
    assert!(row["steps"]["index"].is_object(), "the rest of the cycle goes on: {row}");
    assert_eq!(git(&clone, &["rev-parse", "HEAD"]), before);
    assert!(clone.join("note.md").exists() && !clone.join("closing.md").exists());
}

/// Mail and news come all day, and the scheduled cycle comes once a day. With `LIBRARY_INTAKE_SECONDS` the command also
/// runs between the cycles, on the clock, and no cycle is started for it.
#[test]
fn the_intake_also_runs_on_the_clock_between_the_cycles() {
    let dir = tempdir().unwrap();
    let (home, project) = (dir.path().join("library"), dir.path().join("originals"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("plan.md"), "# Plan\nThe garden plan.\n").unwrap();
    let out = command(&home).args(["init", "--folder", project.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let _room = common::Room::start(|| command(&home));

    let (log, times) = (dir.path().join("rows"), dir.path().join("times"));
    let script = dir.path().join("intake.sh");
    fs::write(&script, format!("date +%s >> '{}'\n", times.display())).unwrap();
    let mut librarian = command(&home)
        .env("LIBRARY_INTAKE_CMD", format!("sh '{}'", script.display()))
        .env("LIBRARY_INTAKE_SECONDS", "5")
        .args(["librarian", "--iterations", "2", "--interval", "3600"])
        .stdout(fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();
    let ran = || -> Vec<u64> {
        fs::read_to_string(&times).unwrap_or_default().lines().map(|l| l.parse().unwrap()).collect()
    };
    let start = std::time::Instant::now();
    while ran().len() < 4 && start.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    std::thread::sleep(std::time::Duration::from_secs(1));
    let _ = librarian.kill();
    let _ = librarian.wait();
    let ran = ran();
    assert!(ran.len() >= 4, "the command ran {} times", ran.len());
    // The first run belongs to the cycle; the ones after it are on the clock.
    assert!(ran[1..].iter().all(|t| t % 5 <= 1), "{ran:?}");
    let rows: Vec<Value> =
        fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let (between, cycles): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|r| r["trigger"] == "intake");
    assert_eq!(cycles.len(), 1, "{rows:?}");
    assert!(between.len() >= 3, "{rows:?}");
    for row in between {
        assert_eq!(row["steps"]["intake"]["status"], "ok", "{row}");
        assert_eq!(row["steps"].as_object().unwrap().len(), 1, "only the intake: {row}");
    }
}

/// A request or a wiki change starts an extra cycle. The scheduled cycle, the only one with the intake, must still come
/// after its interval however often extra cycles run in between.
#[test]
fn the_scheduled_cycle_comes_on_time_while_requests_keep_starting_extra_cycles() {
    let dir = tempdir().unwrap();
    let (home, project) = (dir.path().join("library"), dir.path().join("originals"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("plan.md"), "# Plan\nThe garden plan.\n").unwrap();
    let out = command(&home).args(["init", "--folder", project.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let _room = common::Room::start(|| command(&home));

    let log = dir.path().join("rows");
    let mut librarian = command(&home)
        .env("LIBRARY_INTAKE_CMD", "true")
        .args(["librarian", "--iterations", "2", "--interval", "6"])
        .stdout(fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();
    // Requests come every second, well inside the interval.
    let start = std::time::Instant::now();
    let ended = loop {
        if librarian.try_wait().unwrap().is_some() {
            break true;
        }
        if start.elapsed().as_secs() > 40 {
            break false;
        }
        fs::write(home.join("reindex.request"), "").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
    };
    let _ = librarian.kill();
    let _ = librarian.wait();
    let rows: Vec<Value> =
        fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let scheduled = rows.iter().filter(|r| r.get("trigger").is_none()).count();
    let extra = rows.len() - scheduled;
    assert!(ended, "the second scheduled cycle never came: {scheduled} scheduled, {extra} extra");
    assert_eq!(scheduled, 2);
    assert!(extra > 0, "requests are still answered in between");
    assert!(rows.iter().all(|r| r.get("trigger").is_none() == r["steps"].get("intake").is_some()));
}
