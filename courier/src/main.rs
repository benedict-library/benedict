//! courier — run one shell command for an agent, with a stated reason.
//!
//!   courier --why "<reason>" [--timeout <seconds>] -- '<shell command>'
//!
//! - The full output (stdout and stderr together) goes to a private file; the agent sees all of it when it is
//!   short, otherwise the first and last lines and a note that names the file and the hidden line range.
//! - Every run (and every refusal) is one JSON line in the ledger, with the reason.
//! - A secret value in the reason, the command or the output is taken out of what is kept (the ledger, the output file,
//!   the library's search and record); the command runs, and the agent sees its output, as they are.
//! - An optional deny list (`COURIER_DENY`) refuses accidents such as `rm -rf`. It is not a security boundary:
//!   encodings, indirection and other interpreters get past any pattern list. Isolation is the boundary; set
//!   `COURIER_SANDBOX` to a command prefix (a container or sandbox tool) and every command runs inside it.
//!
//! Settings (environment): COURIER_HOME (state folder, default ~/.local/state/library/courier),
//! COURIER_DENY (deny file), COURIER_SANDBOX (command prefix), COURIER_SHOW (characters shown in full, default 3000).
//! COURIER_LIBRARY (the library's entry command, e.g. `benedict`): each run is handed to it and kept on the session's
//! work (`work ran`), COURIER_WORK naming a work; the footer names the work.
//! What the environment leaves unset of the last three is read from the settings file
//! `$XDG_CONFIG_HOME/benedict/courier.env` (default `~/.config/benedict/courier.env`), which install.sh writes once.

use regex::RegexBuilder;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{exit, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HEAD: usize = 20;
const TAIL: usize = 40;
const LINE_MAX: usize = 400;
const DEFAULT_TIMEOUT: u64 = 300;
/// No limit: a year, so the wait never ends first.
const NO_LIMIT: u64 = 365 * 86_400;

mod file;
mod handoff;
/// The library's own masking of secret values, the same file: what the courier keeps and what the library keeps agree.
#[path = "../../core/src/secrets.rs"]
mod secrets;

#[derive(Debug, PartialEq, Default)]
pub struct Args {
    pub why: String,
    pub timeout: u64,
    pub cmd: String,
    pub write: Option<String>,
    pub edit: Option<String>,
    pub replace: bool,
    /// `--show N|all`: characters shown in full for this run, beside COURIER_SHOW.
    pub show: Option<usize>,
}

pub fn parse(args: &[String]) -> Args {
    let (mut why, mut timeout, mut i) = (String::new(), None, 0);
    let (mut write, mut edit, mut replace, mut show) = (None, None, false, None);
    while i < args.len() {
        match args[i].as_str() {
            "--why" => {
                why = args.get(i + 1).cloned().unwrap_or_default();
                i += 2;
            }
            "--timeout" => {
                timeout = args.get(i + 1).and_then(|s| s.parse().ok());
                i += 2;
            }
            "--write" => {
                write = args.get(i + 1).cloned();
                i += 2;
            }
            "--edit" => {
                edit = args.get(i + 1).cloned();
                i += 2;
            }
            "--replace" => {
                replace = true;
                i += 1;
            }
            "--show" => {
                show = args.get(i + 1).and_then(|s| if s == "all" { Some(usize::MAX) } else { s.parse().ok() });
                i += 2;
            }
            "--" => {
                i += 1;
                break;
            }
            _ => break,
        }
    }
    // One argument is a shell command as written. Several are one command's words: each is quoted, so a word with
    // spaces or quotes reaches the program as it was given (joined bare, they were split again by the shell).
    let rest = &args[i.min(args.len())..];
    let cmd = if rest.len() > 1 { rest.iter().map(|w| sq(w)).collect::<Vec<_>>().join(" ") } else { rest.join(" ") };
    let timeout = timeout.unwrap_or_else(|| if runs_capped(&cmd) { NO_LIMIT } else { default_timeout() });
    Args { why: why.trim().to_string(), timeout, cmd, write, edit, replace, show }
}

/// Whether the command is run by `capped`, a wrapper that sets a time limit of its own from an expected time: the
/// courier then adds no fixed limit, which would stop long work before the wrapper does.
fn runs_capped(cmd: &str) -> bool {
    let first = cmd.trim_start().trim_start_matches('\'').split_whitespace().next().unwrap_or("");
    let first = first.trim_end_matches('\'');
    first == "capped" || first.ends_with("/capped")
}

/// The limit when `--timeout` is not given: the limit of the `capped` that runs courier (`CAPPED_LIMIT_SECONDS`,
/// 0 for none), else `COURIER_TIMEOUT`, else 300 seconds. A courier under capped stopped long work at its own
/// 300 seconds although capped expected more.
fn default_timeout() -> u64 {
    let env = |name: &str| std::env::var(name).ok().and_then(|s| s.trim().parse::<u64>().ok());
    match env("CAPPED_LIMIT_SECONDS") {
        Some(0) => NO_LIMIT,
        Some(s) => s,
        None => env("COURIER_TIMEOUT").unwrap_or(DEFAULT_TIMEOUT),
    }
}

/// `--write` / `--edit`: content or blocks from stdin; one short line back.
fn file_work(a: &Args, dir: &PathBuf, iso: &str, deny: &Option<Vec<(String, String)>>) -> ! {
    let (mode, path) = match (&a.write, &a.edit) {
        (Some(p), None) => ("write", p.clone()),
        (None, Some(p)) => ("edit", p.clone()),
        _ => refuse("use one of --write <path> or --edit <path>"),
    };
    if let Some(rules) = deny {
        match denied(rules, &format!("{mode} {path}")) {
            Ok(Some(name)) => {
                ledger(dir, serde_json::json!({"at": iso, "why": a.why, mode: path, "refused": name}));
                refuse(&format!("{name} (deny list)"));
            }
            Ok(None) => {}
            Err(e) => refuse(&e),
        }
    }
    let mut input = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut input) {
        refuse(&format!("cannot read stdin: {e}"));
    }
    let before = std::fs::read_to_string(&path).ok();
    let after = if mode == "write" {
        if before.is_some() && !a.replace {
            refuse(&format!("{path} exists — add --replace to overwrite, or use --edit"));
        }
        input
    } else {
        let Some(orig) = &before else { refuse(&format!("{path} does not exist")) };
        match file::blocks(&input).and_then(|b| file::apply(orig, &b)) {
            Ok(s) => s,
            Err(e) => refuse(&format!("{path}: {e} (nothing changed)")),
        }
    };
    // write in place so the file keeps its owner and mode
    if let Err(e) = std::fs::write(&path, &after) {
        refuse(&format!("cannot write {path}: {e}"));
    }
    let (was, now) = (before.as_deref().map(file::line_count), file::line_count(&after));
    let line = match was {
        Some(w) => format!("{mode} {path} · {now} lines (was {w})"),
        None => format!("{mode} {path} · {now} lines (new file)"),
    };
    let (work_note, work) = hand_over(&a.why, &format!("{mode} {path}"), 0, &path, &line);
    ledger(dir, serde_json::json!({"at": iso, "why": a.why, mode: path, "lines_before": was, "lines_after": now, "work": work}));
    println!("[courier] {line}{work_note}");
    exit(0)
}

/// How long the library's entry may take to keep a run on the work.
const HAND_OVER_SECONDS: u64 = 15;

/// Hand one run to the library's entry (`COURIER_LIBRARY`), which keeps it on the session's work with `work ran`;
/// `COURIER_WORK` names a work instead. Returns the footer part and the ledger value: the work's ID, null when the
/// library kept nothing (no session and no work), or why it was not kept. A call of the library itself keeps its own
/// record and is not handed over. Nothing here changes the run's output or exit code.
fn hand_over(why: &str, cmd: &str, code: i32, file: &str, shown: &str) -> (String, serde_json::Value) {
    let Some(entry) = setting("COURIER_LIBRARY").filter(|s| !s.trim().is_empty()) else {
        return (String::new(), serde_json::Value::Null);
    };
    let words: Vec<&str> = entry.split_whitespace().collect();
    let name = |w: &str| std::path::Path::new(w.trim_matches('\'')).file_name().map(|n| n.to_owned());
    if cmd.split_whitespace().next().map(name) == Some(name(words[0])) {
        return (String::new(), serde_json::Value::Null);
    }
    let mut command = Command::new(words[0]);
    command.args(&words[1..]).args(["work", "ran"]);
    if let Some(work) = std::env::var("COURIER_WORK").ok().filter(|w| !w.trim().is_empty()) {
        command.args(["--work", work.trim()]);
    }
    command.args([why, cmd, &code.to_string(), file, shown]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let not_kept = |why: &str| {
        let why: String = why.lines().find(|l| !l.trim().is_empty()).unwrap_or("no reason given").chars().take(120).collect();
        (format!(" · work not kept: {}", why.trim()), serde_json::json!({ "not_kept": why.trim() }))
    };
    let child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return not_kept(&format!("{}: {e}", words[0])),
    };
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = match rx.recv_timeout(Duration::from_secs(HAND_OVER_SECONDS)) {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return not_kept(&e.to_string()),
        Err(_) => {
            stop_tree(pid);
            return not_kept(&format!("no answer in {HAND_OVER_SECONDS}s"));
        }
    };
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        return not_kept(if stderr.trim().is_empty() { &stdout } else { &stderr });
    }
    match serde_json::from_str::<serde_json::Value>(stdout.trim()).ok().map(|v| v["work"]["id"].clone()) {
        Some(id) if !id.is_null() => (format!(" · work {id}"), id),
        Some(_) => (String::new(), serde_json::Value::Null),
        None => not_kept(&format!("unreadable answer: {}", stdout.trim())),
    }
}

/// How long the courier waits for the library's search of earlier runs before it runs the command without them
/// (`COURIER_RECALL_SECONDS`, 0 for no search): the median `benedict search` in a courier ledger, 190 runs over
/// seven days, was 5.0 s.
const RECALL_SECONDS: u64 = 5;
/// Earlier runs shown at most.
const RECALL_SHOWN: usize = 3;

/// Before a run, ask the library (`COURIER_LIBRARY … search --json`) with the reason and the command for earlier runs
/// that other works kept (`work ran`), and show them with the command that opens their work, so the agent can take
/// up what was done; the agent chooses. A search past the limit, or one that fails, is skipped and the run goes on.
/// A library call is not searched for. The lines go to standard error so the command's output stays its own.
fn recall(why: &str, cmd: &str) {
    let Some(entry) = setting("COURIER_LIBRARY").filter(|s| !s.trim().is_empty()) else { return };
    let seconds = setting("COURIER_RECALL_SECONDS").and_then(|s| s.trim().parse().ok()).unwrap_or(RECALL_SECONDS);
    let words: Vec<&str> = entry.split_whitespace().collect();
    let name = |w: &str| std::path::Path::new(w.trim_matches('\'')).file_name().map(|n| n.to_owned());
    if seconds == 0 || cmd.split_whitespace().next().map(name) == Some(name(words[0])) {
        return;
    }
    let query: String = format!("{why} {cmd}").chars().take(300).collect();
    let mut command = Command::new(words[0]);
    command.args(&words[1..]).args(["search", "--json", "--question", why, &query]);
    let child = match own_group(command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())).spawn() {
        Ok(c) => c,
        Err(_) => return,
    };
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    // A search that went by words only, its search by meaning failed, ends with 1 and still prints what it found:
    // what it printed is read whatever its code.
    let out = match rx.recv_timeout(Duration::from_secs(seconds)) {
        Ok(Ok(out)) => out,
        Ok(Err(_)) => return,
        Err(_) => {
            stop_tree(pid);
            eprintln!("[courier] earlier runs skipped: no answer in {seconds}s");
            return;
        }
    };
    let Ok(found) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else { return };
    let runs = found["worked"].as_array().into_iter().flatten().filter(|r| r["answer"].as_str().is_some_and(|a| a.starts_with("ran (")));
    for r in runs.take(RECALL_SHOWN) {
        let first: String = r["answer"].as_str().unwrap_or("").lines().next().unwrap_or("").chars().take(200).collect();
        let at: String = r["at"].as_str().unwrap_or("").chars().take(16).collect();
        eprintln!(
            "[courier] earlier run · work {} ({}) · {} {at} · {first} · open: {entry} work show {}",
            r["work"], r["question"].as_str().unwrap_or(""), r["agent"].as_str().unwrap_or(""), r["work"]
        );
    }
}

/// Deny file: one rule per line, `name: regex` (or just `regex`); blank lines and `#` lines are skipped.
pub fn deny_rules(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match l.split_once(": ") {
            Some((n, p)) if n.chars().count() <= 40 => (n.trim().to_string(), p.trim().to_string()),
            _ => (l.to_string(), l.to_string()),
        })
        .collect()
}

/// The name of the first rule the command matches (case-insensitive). A rule that does not compile is an error.
pub fn denied(rules: &[(String, String)], cmd: &str) -> Result<Option<String>, String> {
    for (name, pat) in rules {
        let re = RegexBuilder::new(pat).case_insensitive(true).build().map_err(|e| format!("deny rule '{name}': {e}"))?;
        if re.is_match(cmd) {
            return Ok(Some(name.clone()));
        }
    }
    Ok(None)
}

/// A long line in a long output is cut and says how much was left out; the whole line is in the run file.
fn clip_line(l: &str) -> String {
    let n = l.chars().count();
    if n <= LINE_MAX {
        l.to_string()
    } else {
        format!("{}… [+{} chars of {n}]", l.chars().take(LINE_MAX).collect::<String>(), n - LINE_MAX)
    }
}

/// What the agent sees: everything when short, otherwise head and tail with the hidden range named.
/// The head takes up to HEAD lines within a third of the limit, the tail up to TAIL lines within the rest
/// (at least one line each), so a long output never shows more than about the limit.
pub fn shown(out: &str, full: &str, show_all: usize) -> String {
    if out.chars().count() <= show_all {
        return out.to_string();
    }
    let lines: Vec<String> = out.lines().map(clip_line).collect();
    let size = |l: &String| l.chars().count() + 1;
    let (mut head, mut used) = (0, 0);
    while head < lines.len() && head < HEAD && (head == 0 || used + size(&lines[head]) <= show_all / 3) {
        used += size(&lines[head]);
        head += 1;
    }
    let (mut tail, mut used_tail) = (0, 0);
    while head + tail < lines.len() && tail < TAIL
        && (tail == 0 || used_tail + size(&lines[lines.len() - 1 - tail]) <= show_all - show_all / 3)
    {
        used_tail += size(&lines[lines.len() - 1 - tail]);
        tail += 1;
    }
    let cut = lines.len() - head - tail;
    if cut == 0 {
        return lines.join("\n");
    }
    let mut s: Vec<String> = lines[..head].to_vec();
    s.push(format!("… {cut} lines hidden (lines {}-{} of {full}) — --show all prints every line", head + 1, head + cut));
    s.extend(lines[lines.len() - tail..].iter().cloned());
    s.join("\n")
}

/// Single-quote a string for the shell.
pub fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The script bash runs: the command with stderr joined, inside the sandbox prefix when one is set.
pub fn script(cmd: &str, sandbox: Option<&str>) -> String {
    let inner = format!("{{ {cmd}\n}} 2>&1");
    match sandbox {
        Some(p) => format!("{{ {p} bash -c {}\n}} 2>&1", sq(&inner)),
        None => inner,
    }
}

/// UTC time as (YYYYMMDD-HHMMSS, ISO 8601).
pub fn stamp(secs: u64) -> (String, String) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    (format!("{y:04}{mo:02}{d:02}-{h:02}{m:02}{s:02}"), format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z"))
}

/// One setting: the environment first, else the `NAME=value` line of the settings file (`export`, quotes and a leading
/// `~/` allowed; `#` lines are comments). An agent's shell often skips the login files, so the file is read here.
fn setting(key: &str) -> Option<String> {
    if let Ok(v) = std::env::var(key) {
        return Some(v);
    }
    let text = std::fs::read_to_string(settings_file()?).ok()?;
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.strip_prefix("export ").unwrap_or(l).split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| {
            let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
            match (v.strip_prefix("~/"), user_home()) {
                (Some(rest), Some(h)) => h.join(rest).to_string_lossy().into_owned(),
                _ => v.to_string(),
            }
        })
}

fn user_home() -> Option<PathBuf> {
    // Windows sets USERPROFILE rather than HOME.
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

fn settings_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| user_home().map(|h| h.join(".config")))?;
    Some(base.join("benedict").join("courier.env"))
}

fn home_state() -> PathBuf {
    if let Ok(h) = std::env::var("COURIER_HOME") {
        return PathBuf::from(h);
    }
    // Windows sets USERPROFILE rather than HOME.
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".local/state/library/courier")
}

/// Files only the owner may read: 0600 on Unix. Windows gives a new file the access list of its folder,
/// which in the user's profile admits the user alone.
pub fn private(options: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

/// The command runs in its own process group so a stop at the limit ends everything it started.
fn own_group(command: &mut Command) -> &mut Command {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    // CREATE_NEW_PROCESS_GROUP
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0000_0200);
    command
}

/// bash as the user's PATH names it. Windows looks in System32 before PATH, where bash.exe is WSL's launcher, so
/// courier finds Git Bash (or another bash on PATH) itself.
fn bash() -> Command {
    #[cfg(windows)]
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let candidate = dir.join("bash.exe");
        if candidate.is_file() && !candidate.starts_with(std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_default().join("System32")) {
            return Command::new(candidate);
        }
    }
    Command::new("bash")
}

/// Stop the command and everything it started.
fn stop_tree(pid: u32) {
    #[cfg(unix)]
    let _ = Command::new("kill").args(["-9", "--", &format!("-{pid}")]).stderr(Stdio::null()).status();
    #[cfg(windows)]
    let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

fn ledger(dir: &PathBuf, row: serde_json::Value) {
    if let Ok(mut f) = private(std::fs::OpenOptions::new().create(true).append(true)).open(dir.join("ledger.jsonl")) {
        let _ = writeln!(f, "{row}");
    }
}

fn refuse(msg: &str) -> ! {
    eprintln!("[courier] refused: {msg}");
    exit(2)
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if matches!(argv.first().map(String::as_str), Some("handoff" | "deliver")) {
        match handoff::run(&argv) {
            Ok(code) => exit(code),
            Err(error) => refuse(&error),
        }
    }
    if argv.is_empty() || matches!(argv.first().map(String::as_str), Some("-h" | "--help")) {
        println!("courier --why \"<reason>\" [--timeout <seconds>] [--show <chars>|all] -- '<shell command>'\ncourier handoff ENTRY LIBRARY REQUEST_ID NEW_RECEIPT -- '<host command>'\ncourier deliver ENTRY RECEIPT");
        return;
    }
    let mut a = parse(&argv);
    a.why = secrets::mask(&a.why);
    if a.why.is_empty() {
        refuse("no reason → --why \"<reason>\"");
    }
    if a.write.is_none() && a.edit.is_none() && a.cmd.trim().is_empty() {
        refuse("no command → courier --why \"<reason>\" -- '<command>'");
    }
    let dir = home_state();
    let _ = std::fs::create_dir_all(dir.join("runs"));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (day, iso) = stamp(now);
    // Masked before it is cut: a value cut in the middle is no longer known as one.
    let cmd_short: String = secrets::mask(&a.cmd).chars().take(300).collect();

    // deny list (optional): not set is shown as "not set", a broken file is a failure
    let deny = match setting("COURIER_DENY") {
        Some(p) => match std::fs::read_to_string(&p) {
            Ok(t) => Some(deny_rules(&t)),
            Err(e) => refuse(&format!("COURIER_DENY {p}: {e}")),
        },
        None => None,
    };
    if a.write.is_some() || a.edit.is_some() {
        if setting("COURIER_SANDBOX").is_some_and(|v| !v.trim().is_empty()) {
            ledger(&dir, serde_json::json!({"at": iso, "why": a.why, "refused":"host file mode disabled under COURIER_SANDBOX"}));
            refuse("direct file mode is unavailable under COURIER_SANDBOX; run the file operation inside the configured sandbox");
        }
        file_work(&a, &dir, &iso, &deny);
    }
    if let Some(rules) = &deny {
        match denied(rules, &a.cmd) {
            Ok(Some(name)) => {
                ledger(&dir, serde_json::json!({"at": iso, "why": a.why, "cmd": cmd_short, "refused": name}));
                refuse(&format!("{name} (deny list)"));
            }
            Ok(None) => {}
            Err(e) => refuse(&e),
        }
    }
    let sandbox = setting("COURIER_SANDBOX").filter(|s| !s.trim().is_empty());
    let show_all = a.show.or_else(|| setting("COURIER_SHOW").and_then(|s| s.parse().ok())).unwrap_or(3000usize);

    recall(&a.why, &cmd_short);
    let t0 = Instant::now();
    let mut child = match own_group(
        bash()
            .arg("-c")
            .arg(script(&a.cmd, sandbox.as_deref()))
            // The command reads what was piped to the courier, as it would run without it.
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .spawn()
    {
        Ok(c) => c,
        Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::NotFound => {
            refuse("cannot start bash: courier runs commands with bash; on Windows put Git Bash (Git for Windows) on PATH")
        }
        Err(e) => refuse(&format!("cannot start bash: {e}")),
    };
    let mut stdout = child.stdout.take().expect("piped stdout");
    let collected = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (read_tx, read_rx) = std::sync::mpsc::channel();
    {
        let collected = collected.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            while let Ok(n) = stdout.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                collected.lock().unwrap().extend_from_slice(&chunk[..n]);
            }
            let _ = read_tx.send(());
        });
    }
    // wake as soon as the child ends; past the limit, kill the whole process group
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait().map(|st| st.code().unwrap_or(1)).unwrap_or(1));
    });
    // Only a stop at the limit is reported as one: a command that itself ends with 124 is not.
    let (code, stopped) = match rx.recv_timeout(Duration::from_secs(a.timeout)) {
        Ok(c) => (c, false),
        Err(_) => {
            stop_tree(pid);
            (124, true)
        }
    };
    // After a stop, a process that escaped the stop may still hold the output pipe: keep what came within a few
    // seconds instead of waiting for it.
    if stopped {
        let _ = read_rx.recv_timeout(Duration::from_secs(5));
    } else {
        let _ = read_rx.recv();
    }
    let out = String::from_utf8_lossy(&collected.lock().unwrap()).into_owned();
    let ms = t0.elapsed().as_millis() as u64;
    let kept = secrets::mask(&out);
    let full = dir.join("runs").join(format!("{day}-{}.txt", std::process::id()));
    if let Ok(mut f) = private(std::fs::OpenOptions::new().create(true).write(true).truncate(true)).open(&full) {
        let _ = f.write_all(kept.as_bytes());
    }
    let fp = full.to_string_lossy().into_owned();
    let preview_source = if std::env::var_os("COURIER_ROOM_PREVIEW").is_some() { "private host log" } else { &fp };
    let show = shown(&out, preview_source, show_all);
    let (n_out, n_show) = (out.chars().count(), show.chars().count());
    let (work_note, work) = hand_over(&a.why, &cmd_short, code, &fp, &shown(&kept, preview_source, show_all));
    ledger(&dir, serde_json::json!({"at": iso, "why": a.why, "cmd": cmd_short, "code": code, "ms": ms,
                                    "out_chars": n_out, "shown_chars": n_show, "full": fp,
                                    "sandbox": sandbox.is_some(), "deny": deny.is_some(), "work": work}));
    print!("{show}");
    if !show.is_empty() && !show.ends_with('\n') {
        println!();
    }
    let given = argv.iter().any(|v| v == "--timeout") || std::env::var_os("CAPPED_LIMIT_SECONDS").is_some();
    let timeout_note = match (stopped, given) {
        (true, false) => format!(" · stopped at {}s, no --timeout given (give --timeout SECONDS)", a.timeout),
        (true, true) => format!(" · stopped at {}s limit", a.timeout),
        _ => String::new(),
    };
    let sandbox_note = if sandbox.is_some() { "sandbox on" } else { "sandbox not set" };
    println!("[courier] exit {code} · {:.1}s · shown {n_show} of {n_out} chars · {sandbox_note}{timeout_note}{work_note}", ms as f64 / 1000.0);
    exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn under_capped_no_own_limit() {
        // `capped` sets the limit, so a courier that runs it adds none of its own.
        let a = parse(&v(&["--why", "w", "capped", "--expect", "420", "bash", "-c", "sleep 1"]));
        assert_eq!(a.timeout, NO_LIMIT);
        let b = parse(&v(&["--why", "w", "--", "capped --expect 60 ssh host true"]));
        assert_eq!(b.timeout, NO_LIMIT);
        let c = parse(&v(&["--why", "w", "/home/x/.local/bin/capped", "--expect", "5", "true"]));
        assert_eq!(c.timeout, NO_LIMIT);
        let d = parse(&v(&["--why", "w", "--timeout", "9", "capped", "--expect", "5", "true"]));
        assert_eq!(d.timeout, 9);
    }

    #[test]
    fn parse_reason_timeout_command() {
        let a = parse(&v(&["--why", " build ", "--timeout", "9", "--", "cargo build"]));
        assert_eq!(a, Args { why: "build".into(), timeout: 9, cmd: "cargo build".into(), ..Default::default() });
        // Several words after --: each is quoted, so a word with spaces stays one argument.
        let w = parse(&v(&["--why", "w", "--timeout", "9", "--", "echo", "a b", "it's"]));
        assert_eq!(w.cmd, "'echo' 'a b' 'it'\\''s'");
        let w = parse(&v(&["--why", "w", "--write", "/tmp/f", "--replace"]));
        assert_eq!((w.write.as_deref(), w.replace, w.cmd.as_str()), (Some("/tmp/f"), true, ""));
    }

    #[test]
    fn deny_file_and_match() {
        let rules = deny_rules("# accidents\nrm -rf: \\brm\\s+-\\S*r\\S*f\n\nforce push: git\\s+push\\b.*--force\n");
        assert_eq!(rules.len(), 2);
        assert_eq!(denied(&rules, "RM -rf /tmp/x").unwrap(), Some("rm -rf".into()));
        assert_eq!(denied(&rules, "git push --force origin main").unwrap(), Some("force push".into()));
        assert_eq!(denied(&rules, "git push origin main").unwrap(), None);
        assert!(denied(&deny_rules("bad: ("), "x").is_err());
    }

    #[test]
    fn short_output_is_whole_long_output_names_hidden_range() {
        assert_eq!(shown("a\nb\n", "/f", 3000), "a\nb\n");
        let long: String = (1..=200).map(|i| format!("line {i} {}\n", "x".repeat(30))).collect();
        let s = shown(&long, "/f", 3000);
        assert!(s.starts_with("line 1 "));
        assert!(s.contains("… 140 lines hidden (lines 21-160 of /f) — --show all"));
        assert!(s.trim_end().ends_with(&format!("line 200 {}", "x".repeat(30))));
    }

    #[test]
    fn few_long_lines_stay_within_the_character_limit() {
        // 55 lines over the limit used to come back whole: the limit counts characters, not lines
        let out: String = (1..=55).map(|i| format!("/container-name-{i:02} 0\n")).collect();
        let s = shown(&out, "/f", 600);
        assert!(s.starts_with("/container-name-01 0"));
        assert!(s.trim_end().ends_with("/container-name-55 0"));
        assert!(s.contains("lines hidden (lines "), "{s}");
        let note = s.lines().find(|l| l.contains("lines hidden")).unwrap().chars().count();
        assert!(s.chars().count() <= 600 + note + 2, "{} chars", s.chars().count());
    }

    #[test]
    fn show_takes_a_number_or_all_for_one_run() {
        let a = |v: &[&str]| parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["--why", "r", "--show", "all", "--", "ls"]).show, Some(usize::MAX));
        assert_eq!(a(&["--why", "r", "--show", "8000", "--", "ls"]).show, Some(8000));
        assert_eq!(a(&["--why", "r", "--", "ls"]).show, None);
        // The note on hidden lines says how to see them in one go.
        let long: String = (1..=200).map(|i| format!("line {i} {}\n", "x".repeat(30))).collect();
        assert!(shown(&long, "/f", 3000).contains("--show all"));
    }

    #[test]
    fn sandbox_prefix_wraps_and_quotes() {
        assert_eq!(script("echo hi", None), "{ echo hi\n} 2>&1");
        assert_eq!(script("echo 'a'", Some("env -i")), "{ env -i bash -c '{ echo '\\''a'\\''\n} 2>&1'\n} 2>&1");
    }

    #[test]
    fn a_long_line_says_how_much_was_cut() {
        let line = "x".repeat(LINE_MAX + 50);
        assert_eq!(clip_line(&line), format!("{}… [+50 chars of {}]", "x".repeat(LINE_MAX), LINE_MAX + 50));
    }

    #[test]
    fn utc_stamp() {
        assert_eq!(stamp(0), ("19700101-000000".into(), "1970-01-01T00:00:00Z".into()));
        // expected values from `date -u -d @<secs>`
        assert_eq!(stamp(1_794_810_871).1, "2026-11-16T06:34:31Z");
        assert_eq!(stamp(951_782_400).1, "2000-02-29T00:00:00Z");
    }
}
