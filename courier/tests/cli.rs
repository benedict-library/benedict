//! End-to-end runs of the built binary in a fresh state folder.
use std::process::Command;

fn run(state: &std::path::Path, env: &[(&str, &str)], args: &[&str]) -> (i32, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_courier"));
    // A settings file of the computer running the tests must not leak in: the config folder is the test's own.
    c.args(args).env("COURIER_HOME", state).env("XDG_CONFIG_HOME", state.join("config")).env_remove("COURIER_DENY").env_remove("COURIER_SANDBOX").env_remove("COURIER_SHOW").env_remove("COURIER_LIBRARY");
    for (k, v) in env {
        c.env(k, v);
    }
    let o = c.output().expect("run courier");
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}

fn fresh(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("courier-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn runs_keeps_exit_code_and_ledger() {
    let st = fresh("run");
    let (code, out, _) = run(&st, &[], &["--why", "check", "--", "echo out; echo err >&2; exit 3"]);
    assert_eq!(code, 3);
    assert!(out.contains("out\nerr\n"));
    assert!(out.contains("[courier] exit 3"));
    assert!(out.contains("sandbox not set"));
    let ledger = std::fs::read_to_string(st.join("ledger.jsonl")).unwrap();
    assert!(ledger.contains("\"why\":\"check\"") && ledger.contains("\"code\":3"));
}

#[test]
fn refuses_without_reason_or_command() {
    let st = fresh("refuse");
    assert_eq!(run(&st, &[], &["--", "true"]).0, 2);
    assert_eq!(run(&st, &[], &["--why", "x", "--"]).0, 2);
}

#[test]
fn deny_list_refuses_and_records() {
    let st = fresh("deny");
    std::fs::create_dir_all(&st).unwrap();
    let deny = st.join("deny");
    std::fs::write(&deny, "rm -rf: \\brm\\s+-\\S*r\\S*f\n").unwrap();
    let (code, _, err) = run(&st, &[("COURIER_DENY", deny.to_str().unwrap())], &["--why", "x", "--", "rm -rf /nonexistent-courier"]);
    assert_eq!(code, 2);
    assert!(err.contains("rm -rf (deny list)"));
    assert!(std::fs::read_to_string(st.join("ledger.jsonl")).unwrap().contains("\"refused\":\"rm -rf\""));
    let (code, _, err) = run(&st, &[("COURIER_DENY", "/nonexistent/deny")], &["--why", "x", "--", "true"]);
    assert_eq!(code, 2, "a deny file that cannot be read is a failure, not an open door: {err}");
}

#[test]
fn settings_file_fills_what_the_environment_leaves_unset() {
    let st = fresh("settings");
    let conf = st.join("config/benedict");
    std::fs::create_dir_all(&conf).unwrap();
    let deny = conf.join("courier.deny");
    std::fs::write(&deny, "rm -rf: \\brm\\s+-\\S*r\\S*f\n").unwrap();
    std::fs::write(conf.join("courier.env"), format!("# written by install.sh\nexport COURIER_DENY=\"{}\"\nCOURIER_SHOW=5\n", deny.display())).unwrap();
    let (code, _, err) = run(&st, &[], &["--why", "x", "--", "rm -rf /nonexistent-courier"]);
    assert_eq!(code, 2, "the deny list named in courier.env applies: {err}");
    assert!(err.contains("rm -rf (deny list)"));
    let (code, out, _) = run(&st, &[], &["--why", "x", "--", "seq 1 100"]);
    assert_eq!(code, 0);
    assert!(out.contains("lines hidden"), "COURIER_SHOW from courier.env cuts the output: {out}");
    let (code, _, err) = run(&st, &[("COURIER_DENY", "/nonexistent/deny")], &["--why", "x", "--", "true"]);
    assert_eq!(code, 2, "the environment wins over the file: {err}");
    assert!(err.contains("/nonexistent/deny"));
}

#[test]
fn long_output_is_cut_and_kept_in_full() {
    let st = fresh("long");
    let (code, out, _) = run(&st, &[], &["--why", "x", "--", "seq 1 5000"]);
    assert_eq!(code, 0);
    assert!(out.contains("lines hidden (lines 21-4960 of "));
    let full = out.split(" of ").nth(1).unwrap().split(')').next().unwrap();
    assert_eq!(std::fs::read_to_string(full).unwrap().lines().count(), 5000);
    // --show all prints every line for this run.
    let (code, out, _) = run(&st, &[], &["--why", "x", "--show", "all", "--", "seq 1 5000"]);
    assert_eq!(code, 0);
    assert!(out.contains("\n2500\n") && !out.contains("lines hidden"), "{}", &out[..200]);
}

#[test]
fn sandbox_prefix_is_used() {
    let st = fresh("sandbox");
    let (code, out, _) = run(&st, &[("COURIER_SANDBOX", "env COURIER_INSIDE=yes")], &["--why", "x", "--", "echo $COURIER_INSIDE"]);
    assert_eq!(code, 0);
    assert!(out.starts_with("yes\n") && out.contains("sandbox on"));
}

fn run_in(state: &std::path::Path, env: &[(&str, &str)], args: &[&str], stdin: &str) -> (i32, String, String) {
    use std::io::Write;
    let mut c = Command::new(env!("CARGO_BIN_EXE_courier"));
    c.args(args).env("COURIER_HOME", state).env("XDG_CONFIG_HOME", state.join("config")).env_remove("COURIER_DENY").env_remove("COURIER_SANDBOX").env_remove("COURIER_SHOW");
    for (k, v) in env {
        c.env(k, v);
    }
    let mut ch = c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    ch.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let o = ch.wait_with_output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}

#[test]
fn write_then_edit_with_reason_in_ledger() {
    let st = fresh("write");
    std::fs::create_dir_all(&st).unwrap();
    let f = st.join("note.txt");
    let p = f.to_str().unwrap();
    let (code, out, _) = run_in(&st, &[], &["--why", "make note", "--write", p], "one\ntwo\n");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("2 lines (new file)"));
    assert_eq!(run_in(&st, &[], &["--why", "again", "--write", p], "x\n").0, 2, "no silent overwrite");
    let (code, out, _) = run_in(&st, &[], &["--why", "fix", "--edit", p], "<<<<<<< old\ntwo\n=======\n2\n>>>>>>> new\n");
    assert_eq!(code, 0, "{out}");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\n2\n");
    let (code, _, err) = run_in(&st, &[], &["--why", "fix", "--edit", p], "<<<<<<< old\nmissing\n=======\nz\n>>>>>>> new\n");
    assert_eq!(code, 2);
    assert!(err.contains("nothing changed"));
    assert_eq!(run_in(&st, &[], &["--why", "r", "--write", p, "--replace"], "z\n").0, 0);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "z\n");
    let ledger = std::fs::read_to_string(st.join("ledger.jsonl")).unwrap();
    assert!(ledger.contains("\"why\":\"make note\"") && ledger.contains("\"why\":\"fix\""));
}

#[test]
fn deny_list_covers_file_paths() {
    let st = fresh("denyfile");
    std::fs::create_dir_all(&st).unwrap();
    let deny = st.join("deny");
    std::fs::write(&deny, "secrets: secrets\\.env\n").unwrap();
    let target = st.join("secrets.env");
    let (code, _, err) = run_in(&st, &[("COURIER_DENY", deny.to_str().unwrap())], &["--why", "x", "--write", target.to_str().unwrap()], "K=V\n");
    assert_eq!(code, 2);
    assert!(err.contains("secrets (deny list)") && !target.exists());
}

/// The courier stops nothing: the command runs to its end, and an older call's --timeout says it limits nothing.
#[test]
fn a_command_runs_to_its_end() {
    let st = fresh("no-limit");
    let (code, out, _) = run(&st, &[("COURIER_TIMEOUT", "1")], &["--why", "x", "--timeout", "1", "--", "sleep 2; echo ended"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("ended\n") && out.contains("--timeout limits nothing any more"), "{out}");
}

#[test]
fn file_modes_never_touch_the_host_when_a_sandbox_is_configured() {
    let st = fresh("sandbox-file");
    std::fs::create_dir_all(&st).unwrap();
    let file = st.join("protected");
    std::fs::write(&file, "before").unwrap();
    for option in ["--write", "--edit"] {
        let (code, _, _) = run(&st, &[("COURIER_SANDBOX","false")],
            &["--why","check", option,file.to_str().unwrap(),"--replace"]);
        assert_eq!(code, 2);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "before");
    }
}

/// With COURIER_LIBRARY the run is handed to the library's entry, which keeps it on the session's work, and the footer
/// names the work. A command that is itself a library call is not handed over, and an entry that fails is said.
#[cfg(unix)]
#[test]
fn a_run_is_kept_on_the_work_through_the_library_entry() {
    use std::os::unix::fs::PermissionsExt;
    let st = fresh("work");
    std::fs::create_dir_all(&st).unwrap();
    let seen = st.join("seen");
    let entry = st.join("library");
    let script = |body: &str| {
        std::fs::write(&entry, format!("#!/bin/sh\nprintf '%s\\0' \"$@\" > '{}'\n{body}\n", seen.display())).unwrap();
        std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let args = || std::fs::read_to_string(&seen).unwrap().split('\0').map(str::to_owned).collect::<Vec<_>>();
    let e = entry.to_str().unwrap();
    script(r#"echo '{"work":{"id":42,"opened":false}}'"#);

    let (code, out, _) = run(&st, &[("COURIER_LIBRARY", e)], &["--why", "count", "--", "echo hi; exit 3"]);
    assert_eq!(code, 3, "the command's exit code stays the courier's: {out}");
    assert!(out.contains(" · work 42"), "{out}");
    let given = args();
    assert_eq!(&given[..5], ["work", "ran", "count", "echo hi; exit 3", "3"], "{given:?}");
    assert!(given[5].contains("runs") && given[6].starts_with("hi"), "{given:?}");
    assert!(std::fs::read_to_string(st.join("ledger.jsonl")).unwrap().contains("\"work\":42"));

    // COURIER_WORK names the work.
    run(&st, &[("COURIER_LIBRARY", e), ("COURIER_WORK", "7")], &["--why", "count", "--", "true"]);
    assert_eq!(&args()[..4], ["work", "ran", "--work", "7"]);

    // A file written through the courier is kept too.
    let target = st.join("note.txt");
    let (code, out, _) = run_in(&st, &[("COURIER_LIBRARY", e)], &["--why", "add the note", "--write", target.to_str().unwrap()], "one\n");
    assert_eq!(code, 0);
    assert!(out.contains("work 42"), "{out}");
    assert_eq!(args()[2], "add the note");

    // A library call keeps its own record, so it is not handed over again.
    std::fs::remove_file(&seen).unwrap();
    run(&st, &[("COURIER_LIBRARY", e)], &["--why", "search", "--", &format!("{e} search garden")]);
    assert_eq!(&args()[..2], ["search", "garden"], "a library call was handed over");

    // An entry that fails is said in the footer; the run itself is unchanged.
    script("echo 'no room' >&2; exit 1");
    let (code, out, _) = run(&st, &[("COURIER_LIBRARY", e)], &["--why", "x", "--", "echo ok"]);
    assert_eq!(code, 0);
    assert!(out.contains("work not kept: no room"), "{out}");

    // Without COURIER_LIBRARY nothing is handed over.
    std::fs::remove_file(&seen).unwrap();
    let (_, out, _) = run(&st, &[], &["--why", "x", "--", "echo ok"]);
    assert!(!seen.exists() && !out.contains("work"), "{out}");
}

/// Before the run the courier asks the library for earlier runs like this one (reason and command) and shows them
/// with the way to open their work; the agent chooses. A search past the limit is skipped and the run goes on.
#[cfg(unix)]
#[test]
fn earlier_runs_are_shown_before_the_run_and_a_slow_search_is_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let st = fresh("recall");
    std::fs::create_dir_all(&st).unwrap();
    let entry = st.join("library");
    let script = |body: &str| {
        std::fs::write(&entry, format!("#!/bin/sh\nif [ \"$1\" = search ]; then {body}; fi\necho '{{\"work\":{{\"id\":42}}}}'\n")).unwrap();
        std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let e = entry.to_str().unwrap();
    script(r#"printf '%s\n' '{"worked":[{"work":7,"question":"disk check","agent":"harbor-claude","at":"2026-12-20T10:00:00Z","answer":"ran (exit 0): df -h\nwhy: disk check","source":"/runs/a.txt"},{"work":8,"question":"note","answer":"a judgment, not a run"}]}'; exit 0"#);
    let (code, out, err) = run(&st, &[("COURIER_LIBRARY", e)], &["--why", "disk check", "--", "echo ran"]);
    assert_eq!(code, 0);
    assert!(out.contains("ran"), "{out}");
    assert!(err.contains("earlier run") && err.contains("work 7") && err.contains("df -h") && err.contains(&format!("{e} work show 7")), "{err}");
    assert!(!err.contains("work 8"), "a note that is not a run is not shown: {err}");

    script("sleep 5");
    let t = std::time::Instant::now();
    let (code, out, err) = run(&st, &[("COURIER_LIBRARY", e), ("COURIER_RECALL_SECONDS", "1")], &["--why", "disk check", "--", "echo ran"]);
    assert_eq!(code, 0);
    assert!(out.contains("ran") && err.contains("earlier runs skipped"), "{out} {err}");
    assert!(t.elapsed().as_secs() < 4, "the slow search held the run");

    // A search that went by words only (its search by meaning failed) ends with 1 and still prints what it found,
    // the earlier runs among it.
    script(r#"printf '%s\n' '{"semantic":{"status":"failed"},"worked":[{"work":9,"question":"disk check","agent":"pier-claude","at":"2026-12-21T05:00:00Z","answer":"ran (exit 0): du -sh"}]}'; exit 1"#);
    let (code, _, err) = run(&st, &[("COURIER_LIBRARY", e)], &["--why", "disk check", "--", "echo ran"]);
    assert_eq!(code, 0);
    assert!(err.contains("earlier run") && err.contains("work 9") && err.contains("du -sh"), "{err}");
}

#[test]
fn standard_input_reaches_the_command() {
    // A remote write such as `courier --why w -- 'ssh host "cat > f"' < local` ended as an empty file.
    use std::io::Write;
    let st = fresh("stdin");
    let mut c = Command::new(env!("CARGO_BIN_EXE_courier"));
    c.args(["--why", "pipe", "--", "cat"])
        .env("COURIER_HOME", &st)
        .env("XDG_CONFIG_HOME", st.join("config"))
        .env_remove("COURIER_DENY")
        .env_remove("COURIER_SANDBOX")
        .env_remove("COURIER_LIBRARY")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"carried through\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("carried through\n"), "{}", String::from_utf8_lossy(&out.stdout));
}

#[test]
fn help_names_every_option() {
    let st = fresh("help");
    let (_, help, _) = run(&st, &[], &["--help"]);
    for option in ["--why", "--show"] {
        assert!(help.contains(option), "{help}");
    }
}

/// A shell has already put the variable's value into the command: the value reaches neither the ledger, nor the output
/// file, nor the library (the search before the run and the record after it), and the run itself is unchanged.
#[cfg(unix)]
#[test]
fn a_secret_value_is_not_kept() {
    use std::os::unix::fs::PermissionsExt;
    const HEX: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
    let st = fresh("secret");
    std::fs::create_dir_all(&st).unwrap();
    let (entry, heard) = (st.join("library"), st.join("heard"));
    std::fs::write(&entry, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\necho '{{\"work\":{{\"id\":7}}}}'\n", heard.display())).unwrap();
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The value starts just before the 300 characters the ledger keeps: a cut value would no longer be known as one.
    let pad = "x".repeat(255);
    let cmd = format!("echo {pad} 'Authorization: token {HEX}'; exit 3");
    let (code, out, _) = run(&st, &[("COURIER_LIBRARY", entry.to_str().unwrap())], &["--why", &format!("try TOKEN={HEX}"), "--", &cmd]);
    assert_eq!(code, 3);
    assert!(out.contains(&format!("Authorization: token {HEX}")), "the agent sees the output as it is");
    let mut kept = std::fs::read_to_string(st.join("ledger.jsonl")).unwrap() + &std::fs::read_to_string(&heard).unwrap();
    for f in std::fs::read_dir(st.join("runs")).unwrap().flatten() {
        kept += &std::fs::read_to_string(f.path()).unwrap();
    }
    assert!(kept.contains("search") && kept.contains("ran"), "both library calls were made: {kept}");
    assert!(!kept.contains(&HEX[..8]), "a secret value was kept: {kept}");
}
