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

#[test]
fn timeout_kills_the_group() {
    let st = fresh("timeout");
    let t = std::time::Instant::now();
    let (code, out, _) = run(&st, &[], &["--why", "x", "--timeout", "1", "--", "sleep 30 & sleep 30"]);
    assert_eq!(code, 124);
    assert!(out.contains("stopped at 1s limit"));
    assert!(t.elapsed().as_secs() < 5);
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
