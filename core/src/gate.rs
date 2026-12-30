//! A narrow entrance for agents in other containers: search, read, the list of shelf families, and saving for a
//! caller the owner granted it.
//!
//! `benedict gate --listen ADDRESS` accepts one JSON line per connection,
//! `{"cmd":"search","args":["refund window"]}`, runs that command with this same
//! program and returns its output. Results are masked and recorded exactly as on
//! the command line. Anything else (other commands, `--config`, `--web`, unknown
//! options) is refused, so a caller reaches the library and nothing beside it.
//!
//! Every request shows a pass (`"token"`) that the library's owner issued with `benedict gate pass add NAME`; a
//! request without one is refused before anything else is read. The library keeps only each pass's SHA-256, in
//! `gate-passes` beside its registry, and `benedict gate pass remove NAME` takes a pass back at once.
//!
//! A caller without a pass may prove itself with a key of its own: it answers a challenge the gate gave once
//! (`{"cmd":"nonce"}`) with an Ed25519 signature, and the gate checks it with the public key it keeps under that name
//! (`gate-beings`). A name the gate does not keep yet is kept with its key on its first call from this computer, and
//! from other computers only after the owner runs `benedict gate keys open`.
//!
//! Beside the passes, a request may prove a being instead: the gate hands such a request to an outside verifier the
//! operator names (`LIBRARY_GATE_VERIFY_CMD`) and lets it run as the being the verifier names.
//!
//! What such a being may do beside searching and reading this library is the verifier's answer too (`"may"`): keep a
//! question and its answer here, and work in the meeting-room tasks whose names start with the prefix it gives. The gate
//! keeps nothing about such beings.
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

const MAX_REQUEST: u64 = 16 * 1024;
const MAX_ARGS: usize = 8;
const MAX_RUNNING: usize = 8;
/// How many callers the gate holds at once, those that wait included.
const MAX_OPEN: usize = 64;
/// Set on every command the gate runs for a caller.
pub(crate) const THROUGH_GATE: &str = "LIBRARY_THROUGH_GATE";
/// Set beside it for a being the verifier proved: its search shows this library's hits and nothing else.
pub(crate) const HITS_ONLY: &str = "LIBRARY_GATE_HITS_ONLY";
/// The verifier's own commands at every gate; the operator names more (LIBRARY_GATE_VERIFY_COMMANDS).
const VERIFIER_COMMANDS: [&str; 4] = ["challenge", "memory", "alarm", "who"];

/// Options each command may carry; every one takes a value.
fn options(cmd: &str) -> Option<&'static [&'static str]> {
    match cmd {
        "search" => Some(&["--top", "--question", "--library", "--vector"]),
        "read" => Some(&["--pages", "--question", "--library"]),
        // The families of the shelf: names only, what a search already shows, for a file explorer.
        "families" => Some(&["--library"]),
        // A question and its answer kept in this library, for a caller granted saving (a `--save` pass, a kept key the
        // owner lets save, or a being the verifier lets save).
        "save" => Some(&["--query", "--refs"]),
        _ => None,
    }
}

/// The commands the operator adds at this gate (LIBRARY_GATE_COMMANDS, `NAME=WORD,WORD;NAME=WORD`): each runs as
/// `benedict NAME WORD …`, which an add-on program `benedict-NAME` answers, and only the named first words pass.
fn added(cmd: &str) -> Option<Vec<String>> {
    let spec = std::env::var("LIBRARY_GATE_COMMANDS").ok()?;
    spec.split(';').find_map(|part| {
        let (name, words) = part.split_once('=')?;
        (name.trim() == cmd).then(|| words.split(',').map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).collect())
    })
}

fn added_args(cmd: &str, words: &[String], args: &[Value]) -> Result<Vec<String>> {
    if args.is_empty() || args.len() > MAX_ARGS {
        return Err(format!("args must hold 1 to {MAX_ARGS} values"));
    }
    let mut out = vec![cmd.to_owned()];
    for v in args {
        let s = v.as_str().ok_or("args must be text")?;
        if s.contains(['\n', '\r', '\0']) {
            return Err("args must be one line each".into());
        }
        if s.starts_with('-') {
            return Err(format!("option {s} is not available here"));
        }
        out.push(s.to_owned());
    }
    if !words.iter().any(|w| *w == out[1]) {
        return Err(format!("{cmd} takes {} here", words.join(", ")));
    }
    Ok(out)
}

/// A caller's work in the reading room: open, note, show and list, with no option, so a note's source
/// and the work stay in this library; `ran` and `condition` name files of this computer and stay at home.
fn work_args(args: &[Value]) -> Result<Vec<String>> {
    const USE: &str = "work takes open QUESTION INITIAL, note ID JUDGMENT [SOURCE], show ID or list here";
    let mut out = vec!["work".to_owned()];
    for v in args {
        let s = v.as_str().ok_or("args must be text")?;
        if s.contains(['\n', '\r', '\0']) {
            return Err("args must be one line each".into());
        }
        if s.starts_with('-') {
            return Err(format!("option {s} is not available here"));
        }
        out.push(s.to_owned());
    }
    let number = |s: &String| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match &out[1..] {
        [a, q, i] if a == "open" && !q.trim().is_empty() && !i.trim().is_empty() => Ok(out),
        [a, id, j, ..] if a == "note" && out.len() <= 5 && number(id) && !j.trim().is_empty() => Ok(out),
        [a, id] if a == "show" && number(id) => Ok(out),
        [a] if a == "list" => Ok(out),
        _ => Err(USE.into()),
    }
}

/// A caller's meeting room: open, list, get (with --lines) and put or add a value. A value comes as the
/// last word, the only one that may hold several lines, and the gate hands it to the command on standard input
/// (`input`), so nothing names a file of this computer.
fn task_args(args: &[Value]) -> Result<Vec<String>> {
    const USE: &str = "task takes open NAME, list TASK, get TASK KEY [--lines A-B], put TASK SLOT VALUE or add TASK KEY VALUE here";
    let words: Vec<&str> = args.iter().map(|v| v.as_str().ok_or_else(|| "args must be text".to_owned())).collect::<Result<_>>()?;
    let valued = matches!(words.first(), Some(&"put" | &"add"));
    for (i, s) in words.iter().enumerate() {
        let last = i + 1 == words.len();
        if s.contains('\0') || (!(valued && last) && s.contains(['\n', '\r'])) {
            return Err("args must be one line each, but a value".into());
        }
        if s.trim().is_empty() {
            return Err(USE.into());
        }
    }
    let mut out = vec!["task".to_owned()];
    out.extend(words.iter().map(|s| s.to_string()));
    let plain = |s: &&str| !s.starts_with('-');
    match words.as_slice() {
        ["open" | "list", a] if plain(a) => Ok(out),
        ["get", t, k] if plain(t) && plain(k) => Ok(out),
        ["get", t, k, "--lines", span] if plain(t) && plain(k) && span.bytes().all(|b| b.is_ascii_digit() || b == b'-') => Ok(out),
        ["put" | "add", t, k, _] if plain(t) && plain(k) => Ok(out),
        _ => Err(USE.into()),
    }
}

/// What a command reads on standard input: a meeting room's value, which travels as the request's last word.
fn input_of(mut args: Vec<String>) -> (Vec<String>, Option<String>) {
    match (args.first().map(String::as_str), args.get(1).map(String::as_str)) {
        (Some("task"), Some("put")) => {
            let value = args.pop();
            (args, value)
        }
        (Some("task"), Some("add")) => {
            let value = args.pop();
            let key = args.pop().unwrap_or_default();
            args.extend(["--stdin".to_owned(), key.clone(), "--key".to_owned(), key]);
            (args, value)
        }
        _ => (args, None),
    }
}

/// The check every request passes before anything runs.
pub fn allowed(request: &Value) -> Result<Vec<String>> {
    const KNOWN: &str = "cmd must be search, read, families, save, work, task or a command this gate adds";
    let cmd = request["cmd"].as_str().ok_or(KNOWN)?;
    let args = request["args"].as_array().ok_or("args must be a list")?;
    if cmd == "work" {
        return work_args(args);
    }
    if cmd == "task" {
        return task_args(args);
    }
    if options(cmd).is_none()
        && let Some(words) = added(cmd)
    {
        return added_args(cmd, &words, args);
    }
    let known = options(cmd).ok_or(KNOWN)?;
    let listing = cmd == "families";
    if (args.is_empty() && !listing) || args.len() > MAX_ARGS {
        return Err(format!("args must hold 1 to {MAX_ARGS} values"));
    }
    let mut out = vec![cmd.to_owned()];
    let mut values = args.iter();
    let mut positional = false;
    let mut words = 0;
    while let Some(v) = values.next() {
        let s = v.as_str().ok_or("args must be text")?;
        if s.contains(['\n', '\r', '\0']) {
            return Err("args must be one line each".into());
        }
        if s.starts_with('-') {
            if !known.contains(&s) {
                return Err(format!("option {s} is not available here"));
            }
            let value = values
                .next()
                .and_then(Value::as_str)
                .filter(|x| !x.starts_with('-') && !x.contains(['\n', '\r', '\0']))
                .ok_or(format!("{s} needs a value"))?;
            out.extend([s.to_owned(), value.to_owned()]);
        } else {
            positional = true;
            words += 1;
            out.push(s.to_owned());
        }
    }
    if listing && positional {
        return Err("families takes no query".into());
    }
    if cmd == "save" && words != 2 {
        return Err("save takes a question and an answer".into());
    }
    if !positional && !listing {
        return Err("give a query or a page to read".into());
    }
    Ok(out)
}

const NEED_PASS: &str = "this gate needs a pass: ask the library's owner for one (benedict gate pass add NAME) and \
put it in the gate row's \"token\"";
const NO_PASSES: &str =
    "this gate has issued no pass yet: the library's owner runs benedict gate pass add NAME";

/// The file of issued passes: one line per pass, its name and the SHA-256 of its text.
fn passes_file() -> std::path::PathBuf {
    crate::rooms::data_dir().join("gate-passes")
}

/// One issued pass: its name, the SHA-256 of its text, and whether it may save.
struct Pass {
    name: String,
    hash: String,
    save: bool,
}

/// One line per pass: `NAME HASH`, and ` save` after a pass that may save.
fn passes() -> Vec<Pass> {
    std::fs::read_to_string(passes_file())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let (name, hash) = (words.next()?, words.next()?);
            Some(Pass { name: name.to_owned(), hash: hash.to_owned(), save: words.next() == Some("save") })
        })
        .collect()
}

fn save_passes(kept: &[Pass]) -> Result<()> {
    let text: String = kept
        .iter()
        .map(|p| format!("{} {}{}\n", p.name, p.hash, if p.save { " save" } else { "" }))
        .collect();
    let path = passes_file();
    // `create` asks for a new file; an existing one is replaced and keeps its permissions.
    crate::files::atomic(&path, text.as_bytes(), !path.exists())
}

fn digest(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

/// Compare in time that does not depend on where the first difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// Whether passes still open the gate: open (the default), closed (only proven beings), or limited (search and read
/// only, while the verifier's way is being repaired). Kept in `gate-pass-mode` beside the registry.
fn pass_mode_file() -> std::path::PathBuf {
    crate::rooms::data_dir().join("gate-pass-mode")
}

fn pass_mode() -> String {
    std::fs::read_to_string(pass_mode_file()).unwrap_or_default().trim().to_string()
}

/// The beings that prove themselves with a key of their own: one line per being, its name and its Ed25519 public key
/// in hex. Kept beside the registry, as the passes are.
fn beings_file() -> PathBuf {
    crate::rooms::data_dir().join("gate-beings")
}

/// Present when the owner lets new names in from other computers too (`benedict gate keys open`).
fn keys_open_file() -> PathBuf {
    crate::rooms::data_dir().join("gate-keys-open")
}

/// One line per being: `NAME KEY`, and ` save` after a being the owner lets save (`gate keys save NAME`).
fn beings() -> Vec<(String, String, bool)> {
    std::fs::read_to_string(beings_file())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            Some((words.next()?.to_owned(), words.next()?.to_owned(), words.next() == Some("save")))
        })
        .collect()
}

fn save_beings(kept: &[(String, String, bool)]) -> Result<()> {
    let text: String = kept.iter().map(|(n, k, s)| format!("{n} {k}{}\n", if *s { " save" } else { "" })).collect();
    let path = beings_file();
    crate::files::atomic(&path, text.as_bytes(), !path.exists())
}

/// How long a challenge the gate gave stays good, and how many may wait at once.
const NONCE_LIFE: Duration = Duration::from_secs(60);
const MAX_NONCES: usize = 4096;

/// The challenges given and not yet answered, each with when it was given. One answer uses one up.
fn nonces() -> &'static Mutex<HashMap<String, Instant>> {
    static NONCES: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    NONCES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn new_nonce() -> Result<String> {
    let nonce = random_token()?;
    let mut given = nonces().lock().map_err(|_| "the gate lost its challenges")?;
    given.retain(|_, at| at.elapsed() < NONCE_LIFE);
    if given.len() >= MAX_NONCES {
        return Err("the library is busy; try again".into());
    }
    given.insert(nonce.clone(), Instant::now());
    Ok(nonce)
}

fn take_nonce(nonce: &str) -> bool {
    nonces().lock().ok().and_then(|mut given| given.remove(nonce)).is_some_and(|at| at.elapsed() < NONCE_LIFE)
}

/// What a caller signs for one request: the challenge, the command and its arguments, so a signature holds for that
/// request only.
pub(crate) fn signed_text(nonce: &str, cmd: &str, args: &Value) -> String {
    format!("benedict gate\n{nonce}\n{cmd}\n{args}")
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    (text.len() % 2 == 0)
        .then(|| (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect())
        .flatten()
}

/// Whether a name the gate does not keep yet may be kept now: from this computer always, from others when the owner
/// opened the keys.
fn may_keep_new(near: bool, open: bool) -> bool {
    near || open
}

/// A request signed with the caller's own key (`"signed": {name, public, nonce, signature}`): the challenge must be one
/// this gate gave and not yet used, the signature must hold for the key, and the name must be kept with that key or
/// not kept yet. Returns the caller the records name and whether the owner lets it save.
fn keyed(request: &Value, near: bool) -> Result<(String, bool)> {
    let taken = keys_taken()?;
    let s = &request["signed"];
    let name = s["name"].as_str().filter(|n| valid_name(n)).ok_or("signed.name is 1 to 64 letters, digits, '-', '_' or '.'")?;
    let public = s["public"].as_str().and_then(unhex).filter(|p| p.len() == 32).ok_or("signed.public is an Ed25519 public key in hex")?;
    let signature = s["signature"].as_str().and_then(unhex).ok_or("signed.signature is in hex")?;
    if !s["nonce"].as_str().is_some_and(take_nonce) {
        return Err("the nonce is not one this gate gave, or it was used or is too old: ask for a new one ({\"cmd\":\"nonce\"})".into());
    }
    let text = signed_text(s["nonce"].as_str().unwrap_or(""), request["cmd"].as_str().unwrap_or(""), &request["args"]);
    UnparsedPublicKey::new(&ED25519, &public)
        .verify(text.as_bytes(), &signature)
        .map_err(|_| "the signature does not hold for this key and request")?;
    let public = hex(&public);
    // One thread at a time reads and keeps the list, so two first calls cannot both take one name.
    static KEEPING: Mutex<()> = Mutex::new(());
    let _one = KEEPING.lock().map_err(|_| "the gate lost its list of beings")?;
    let mut kept = beings();
    let mut save = false;
    match kept.iter().find(|(n, _, _)| n == name) {
        Some((_, k, s)) if same(k, &public) => save = *s,
        Some(_) => return Err(format!("{name} is kept here with another key")),
        None if !taken => {
            return Err(format!("{name} is not kept here, and this gate keeps no new names (LIBRARY_GATE_KEYS=kept): its owner adds one \
with benedict gate keys add NAME PUBLIC"));
        }
        None if !may_keep_new(near, keys_open_file().exists()) => {
            return Err(format!(
                "{name} is not kept here yet, and this gate keeps new names from its own computer only: the library's \
owner lets other computers in with benedict gate keys open"
            ));
        }
        None => {
            kept.push((name.to_owned(), public, false));
            save_beings(&kept)?;
        }
    }
    Ok((format!("agent:{name}"), save))
}

/// Whether a new name may be kept with its key (LIBRARY_GATE_KEYS): yes unless the operator says `kept`, which takes the
/// names already kept only; `off` takes no agent's own key at all. Any other word is refused, so a slip opens nothing.
fn keys_taken() -> Result<bool> {
    match std::env::var("LIBRARY_GATE_KEYS").unwrap_or_default().trim() {
        "" => Ok(true),
        "kept" => Ok(false),
        "off" => Err("this gate takes no agent's own key (LIBRARY_GATE_KEYS=off)".into()),
        other => Err(format!("LIBRARY_GATE_KEYS is kept or off, not {other}")),
    }
}

/// What an admitted caller may do: one with a pass or a kept key as the owner granted it, saving or not, or a being the
/// outside verifier proves, as the verifier answers.
#[derive(Debug, PartialEq)]
enum Grant {
    Kept { save: bool },
    Proven { save: bool, tasks: Option<String> },
}

impl Grant {
    /// The verifier's `"may"`: `"save": true` and `"tasks": PREFIX`. An empty prefix would open every room, so it
    /// opens none.
    fn proven(may: &Value) -> Self {
        let tasks = may["tasks"].as_str().filter(|p| !p.trim().is_empty()).map(str::to_owned);
        Self::Proven { save: may["save"] == true, tasks }
    }
}

/// A request passes when it shows the text of a pass the library still keeps, a signature of a kept key, or a being
/// the outside verifier proves. The passes and keys are read for every request, so a removed one stops working at
/// once. Returns the caller's name (the record names that caller) and what it may do. `near` says the request came
/// from this computer.
fn admitted(request: &Value, near: bool) -> Result<(String, Grant)> {
    if request["signed"].is_object() {
        return keyed(request, near).map(|(caller, save)| (caller, Grant::Kept { save }));
    }
    if request["being"].is_object() || request["lease"].is_object() {
        let v = verifier(request)?;
        if let Some(e) = v["error"].as_str() {
            return Err(e.into());
        }
        let caller = v["caller"].as_str().filter(|c| !c.is_empty()).ok_or("the verifier named nobody")?;
        let caller = match v.get("lease").filter(|l| l.is_object()) {
            Some(lease) => format!("{caller}\u{0}{lease}"),
            None => caller.to_string(),
        };
        return Ok((caller, Grant::proven(&v["may"])));
    }
    match pass_mode().as_str() {
        "closed" => return Err("passes are closed at this gate: prove the being through the gate's verifier".into()),
        // What the operator added stays open to passes while the gate is limited.
        "limited"
            if !matches!(request["cmd"].as_str(), Some("search" | "read"))
                && !request["cmd"].as_str().is_some_and(|c| options(c).is_none() && added(c).is_some()) =>
        {
            return Err("passes allow search, read and the commands this gate adds only while this gate is limited".into());
        }
        _ => {}
    }
    let kept = passes();
    if kept.is_empty() {
        return Err(NO_PASSES.into());
    }
    let shown = request["token"].as_str().ok_or(NEED_PASS)?;
    let hash = digest(shown);
    kept.into_iter().find(|p| same(&p.hash, &hash)).map(|p| (p.name, Grant::Kept { save: p.save })).ok_or(NEED_PASS.into())
}

/// What a being the verifier proves may run here: it searches and reads this library, and as far as the verifier lets it
/// (`save`, `tasks`) saves without citing another library and works in the meeting-room tasks with that prefix. Nothing
/// reaches another library through this gate, the reading room, the librarian or a command the operator adds.
fn proven_may(args: &[String], save: bool, tasks: Option<&str>) -> Result<()> {
    if args.iter().any(|a| a == "--library") {
        return Err("a being the verifier proves reads this library only".into());
    }
    match args[0].as_str() {
        "search" | "read" => Ok(()),
        "save" if save => {
            let refs = args.iter().skip_while(|a| *a != "--refs").nth(1).map_or("", String::as_str);
            if refs.split([',', '\n']).any(|r| r.trim().split_once(':').is_some_and(|(k, _)| k != "shelf")) {
                return Err("a being the verifier proves cites this library only".into());
            }
            Ok(())
        }
        "task" => match tasks {
            Some(prefix) if args.get(1).is_some_and(|a| a != "open") && args.get(2).is_some_and(|t| t.starts_with(prefix)) => Ok(()),
            Some(prefix) => Err(format!("this being works in the meeting-room tasks named {prefix}… only")),
            None => Err("this being may not task here: the verifier did not let it".into()),
        },
        cmd => Err(format!("this being may not {cmd} here: the verifier did not let it")),
    }
}

/// Whether a command is the verifier's to answer: its own four, and those the operator names
/// (LIBRARY_GATE_VERIFY_COMMANDS, `WORD,WORD`). A command of the gate itself stays the gate's.
fn for_verifier(cmd: &str) -> bool {
    let own = options(cmd).is_some() || matches!(cmd, "work" | "task" | "nonce");
    let named = std::env::var("LIBRARY_GATE_VERIFY_COMMANDS").unwrap_or_default();
    VERIFIER_COMMANDS.contains(&cmd) || (!own && !cmd.is_empty() && named.split(',').any(|w| w.trim() == cmd))
}

/// The outside verifier the operator names (LIBRARY_GATE_VERIFY_CMD) for a request that proves a being instead of
/// showing a pass: the gate writes the request on its standard input and reads one JSON answer — `{"reply": X}` is sent
/// back as it is, `{"caller": NAME, "lease"?: L, "may"?: M}` lets the request run as NAME (with L beside the answer), and
/// `{"error": E}` refuses it. The gate itself keeps no list of beings and checks no signature.
fn verifier(request: &Value) -> Result<Value> {
    let command = std::env::var("LIBRARY_GATE_VERIFY_CMD")
        .ok()
        .filter(|c| !c.trim().is_empty())
        .ok_or("this gate takes passes only: no verifier is set for beings (LIBRARY_GATE_VERIFY_CMD)")?;
    let mut child = Command::new("sh")
        .args(["-c", &command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("the verifier could not start: {e}"))?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(request.to_string().as_bytes()).map_err(|e| format!("the verifier did not take the request: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("the verifier did not answer: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok().filter(Value::is_object))
        .ok_or_else(|| "the verifier gave no answer".into())
}

/// 256 random bits as hex, from the operating system's random source.
fn random_token() -> Result<String> {
    #[cfg(unix)]
    {
        let mut bytes = [0u8; 32];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .map_err(|e| format!("cannot read random bytes: {e}"))?;
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }
    #[cfg(not(unix))]
    {
        use std::hash::{BuildHasher, Hasher};
        // Each RandomState is keyed from the operating system's random source (see the room's token).
        Ok((0..4u64)
            .map(|i| {
                let mut h = std::collections::hash_map::RandomState::new().build_hasher();
                h.write_u64(i);
                format!("{:016x}", h.finish())
            })
            .collect())
    }
}

fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// `benedict gate pass add NAME | list | remove NAME`
fn pass(args: &[String]) -> Result<()> {
    let mut kept = passes();
    match args {
        [cmd, name, rest @ ..] if cmd == "add" && (rest.is_empty() || rest == ["--save"]) => {
            if !valid_name(name) {
                return Err("a pass name is 1 to 64 letters, digits, '-', '_' or '.'".into());
            }
            let token = random_token()?;
            let save = !rest.is_empty();
            kept.retain(|p| &p.name != name);
            kept.push(Pass { name: name.clone(), hash: digest(&token), save });
            save_passes(&kept)?;
            crate::out::line(json!({"pass":name,"token":token,"save":save,
                "note":"shown once: give it to the caller, who puts it in the gate row's \"token\""}));
        }
        [cmd] if cmd == "list" => {
            crate::out::line(json!({"passes":kept.iter().map(|p| &p.name).collect::<Vec<_>>(),
                "save":kept.iter().filter(|p| p.save).map(|p| &p.name).collect::<Vec<_>>()}));
        }
        [cmd, name] if cmd == "remove" => {
            let before = kept.len();
            kept.retain(|p| &p.name != name);
            if kept.len() == before {
                return Err(format!("no pass named {name}"));
            }
            save_passes(&kept)?;
            crate::out::line(json!({"removed":name}));
        }
        [cmd] if cmd == "open" => {
            match std::fs::remove_file(pass_mode_file()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("cannot keep the pass mode: {e}")),
                _ => {}
            }
            crate::out::line(json!({"passes": "open"}));
        }
        [cmd] if cmd == "close" || cmd == "reopen" => {
            let mode = if cmd == "close" { "closed" } else { "limited" };
            std::fs::write(pass_mode_file(), mode).map_err(|e| format!("cannot keep the pass mode: {e}"))?;
            crate::out::line(json!({"passes": mode}));
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// `benedict gate keys list | open | close | remove NAME | save NAME | add NAME PUBLIC`
fn keys(args: &[String]) -> Result<()> {
    match args {
        [cmd] if cmd == "list" => {
            let kept = beings();
            crate::out::line(json!({"beings": kept.iter().map(|(n, _, _)| n).collect::<Vec<_>>(),
                "save": kept.iter().filter(|(_, _, s)| *s).map(|(n, _, _)| n).collect::<Vec<_>>(),
                "new_names": if keys_open_file().exists() { "from any computer" } else { "from this computer only" }}));
        }
        // The owner lets a kept being save here, as a pass issued with --save.
        [cmd, name] if cmd == "save" => {
            let mut kept = beings();
            let being = kept.iter_mut().find(|(n, _, _)| n == name).ok_or(format!("no being named {name}"))?;
            being.2 = true;
            save_beings(&kept)?;
            crate::out::line(json!({"save": name}));
        }
        [cmd] if cmd == "open" => {
            std::fs::write(keys_open_file(), "open\n").map_err(|e| format!("cannot keep the setting: {e}"))?;
            crate::out::line(json!({"new_names": "from any computer"}));
        }
        [cmd] if cmd == "close" => {
            match std::fs::remove_file(keys_open_file()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("cannot keep the setting: {e}")),
                _ => {}
            }
            crate::out::line(json!({"new_names": "from this computer only"}));
        }
        [cmd, name] if cmd == "remove" => {
            let mut kept = beings();
            let before = kept.len();
            kept.retain(|(n, _, _)| n != name);
            if kept.len() == before {
                return Err(format!("no being named {name}"));
            }
            save_beings(&kept)?;
            crate::out::line(json!({"removed": name}));
        }
        // A resident on another computer, kept by the owner with the public key its computer showed (`gate key`).
        [cmd, name, public] if cmd == "add" => {
            if !valid_name(name) {
                return Err("a being's name is 1 to 64 letters, digits, '-', '_' or '.'".into());
            }
            let public = unhex(public)
                .filter(|p| p.len() == 32)
                .map(|p| hex(&p))
                .ok_or("the public key is 64 hex characters, as benedict gate key shows it")?;
            let mut kept = beings();
            let save = kept.iter().any(|(n, k, s)| n == name && same(k, &public) && *s);
            kept.retain(|(n, _, _)| n != name);
            kept.push((name.clone(), public, save));
            save_beings(&kept)?;
            crate::out::line(json!({"kept": name}));
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// `benedict gate key`: this agent's name and public key (LIBRARY_AGENT, else the computer's name), made on first use,
/// for the owner of a gate on another computer to keep (`gate keys add NAME PUBLIC`).
fn show_key() -> Result<()> {
    let name = agent_name();
    let key = own_key(&name)?;
    crate::out::line(json!({"name": name, "public": hex(key.public_key().as_ref())}));
    Ok(())
}

/// The name an agent proves itself under: LIBRARY_AGENT, else the computer's name.
pub(crate) fn agent_name() -> String {
    std::env::var("LIBRARY_AGENT")
        .ok()
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_owned()).unwrap_or_default())
}

/// This computer's key for the agent NAME, made on its first use and kept readable by its owner only, in the
/// account's Benedict folder (`keys/NAME.pk8`).
pub(crate) fn own_key(name: &str) -> Result<Ed25519KeyPair> {
    if !valid_name(name) {
        return Err(format!("LIBRARY_AGENT {name:?} cannot name a key: use 1 to 64 letters, digits, '-', '_' or '.'"));
    }
    let dir = crate::sandbox::account_dir().ok_or("no folder for this account's keys (HOME is not set)")?.join("keys");
    let path = dir.join(format!("{name}.pk8"));
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
            let made = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).map_err(|_| "cannot make a key")?;
            match crate::files::atomic(&path, made.as_ref(), true) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                            .map_err(|e| format!("cannot keep {} private: {e}", path.display()))?;
                    }
                    made.as_ref().to_vec()
                }
                // A first search asks several gates at once, and each makes the key: the one kept first is the agent's.
                Err(e) => std::fs::read(&path).map_err(|_| e)?,
            }
        }
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| format!("{} is not a key", path.display()))
}

/// The fields that prove the agent NAME for one request: its name, its public key, the challenge and the signature.
pub(crate) fn sign(name: &str, key: &Ed25519KeyPair, nonce: &str, cmd: &str, args: &Value) -> Value {
    let signature = key.sign(signed_text(nonce, cmd, args).as_bytes());
    json!({"name": name, "public": hex(key.public_key().as_ref()), "nonce": nonce, "signature": hex(signature.as_ref())})
}

const USAGE: &str = "usage: benedict gate --listen HOST:PORT | gate pass add NAME [--save] | gate pass list | gate pass remove NAME \
| gate pass close | gate pass reopen | gate pass open | gate key | gate keys list | gate keys add NAME PUBLIC | gate keys open \
| gate keys close | gate keys remove NAME | gate keys save NAME \
| gate send KEY NAME [ARG…]";

fn answer(stream: &mut TcpStream, value: &Value) {
    let _ = writeln!(stream, "{value}");
}

fn run_one(args: &[String], caller: &str, hits_only: bool) -> Value {
    let Ok(program) = std::env::current_exe() else {
        return json!({"error": "gate cannot find its program"});
    };
    let (args, input) = input_of(args.to_vec());
    run_program(&program, &args, caller, input, hits_only)
}

fn run_program(program: &std::path::Path, args: &[String], caller: &str, input: Option<String>, hits_only: bool) -> Value {
    let mut command = Command::new(program);
    if hits_only {
        command.env(HITS_ONLY, "1");
    }
    let child = command
        .args(args)
        .env("LIBRARY_AGENT", caller)
        // What a caller names is not a file of this computer to read into the library.
        .env(THROUGH_GATE, "1")
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return json!({"error": "gate cannot start the command"});
    };
    // Read while waiting: a result larger than the pipe buffer would otherwise block the command.
    fn collect(
        pipe: Option<impl Read + Send + 'static>,
    ) -> Option<std::thread::JoinHandle<String>> {
        pipe.map(|mut p| {
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = p.read_to_string(&mut text);
                text
            })
        })
    }
    if let (Some(value), Some(mut pipe)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = pipe.write_all(value.as_bytes());
        });
    }
    let reader = collect(child.stdout.take());
    let errors = collect(child.stderr.take());
    // A command is waited for until it ends. How long commands took before says nothing on a computer that is busy now:
    // a limit made of it stopped the searches that came together, and their library was missing from the result.
    if child.wait().is_err() {
        return json!({"error": "gate lost the command"});
    }
    let text = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    let errors = errors.and_then(|r| r.join().ok()).unwrap_or_default();
    // Benedict reports a refused command as one JSON object on standard error.
    let error = serde_json::from_str::<Value>(errors.trim())
        .ok()
        .filter(|v| v["error"].is_string());
    // A command that answers in plain text (a meeting room's value) comes back as {"text": …}.
    serde_json::from_str(text.trim())
        .ok()
        .or(error)
        .or_else(|| (!text.trim().is_empty()).then(|| json!({ "text": text })))
        .unwrap_or_else(|| json!({"error": "the command gave no result"}))
}

/// The places of the commands that may run at once. A caller that finds none free waits for one, as long as those before
/// it take: refused at once, the ninth of the searches that came together left its library out of the result.
struct Turns {
    free: Mutex<usize>,
    freed: Condvar,
}
static TURNS: Turns = Turns { free: Mutex::new(MAX_RUNNING), freed: Condvar::new() };

struct Turn<'a>(&'a Turns);

impl Turns {
    fn take(&self) -> Turn<'_> {
        let free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let mut free = self.freed.wait_while(free, |free| *free == 0).unwrap_or_else(PoisonError::into_inner);
        *free -= 1;
        Turn(self)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.0.freed.notify_one();
    }
}

fn handle(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut line = String::new();
    let read = BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line);
    if read.is_err() || !line.ends_with('\n') {
        return answer(&mut stream, &json!({"error": "send one JSON line"}));
    }
    let request = match serde_json::from_str::<Value>(&line) {
        Ok(v) => v,
        Err(_) => return answer(&mut stream, &json!({"error": "send one JSON line"})),
    };
    // A challenge for a caller that proves itself with its own key: good once, for a minute.
    if request["cmd"] == "nonce" {
        let reply = new_nonce().map_or_else(|e| json!({ "error": e }), |n| json!({ "nonce": n }));
        return answer(&mut stream, &reply);
    }
    // What follows starts programs, so only a few go at a time.
    let _turn = TURNS.take();
    // A being's own steps (a challenge, its memory head, an alarm, who signed a request) and the commands the operator
    // names are the verifier's to answer.
    if request["cmd"].as_str().is_some_and(for_verifier) {
        let reply = match verifier(&request) {
            Ok(v) => v.get("reply").cloned().unwrap_or_else(|| json!({ "error": v["error"].as_str().unwrap_or("the verifier gave no reply") })),
            Err(e) => json!({ "error": e }),
        };
        return answer(&mut stream, &reply);
    }
    let near = stream.peer_addr().is_ok_and(|a| a.ip().is_loopback());
    let proven = request["signed"].is_null() && (request["being"].is_object() || request["lease"].is_object());
    let granted = |(caller, grant): (String, Grant)| -> Result<(Vec<String>, String)> {
        let args = allowed(&request)?;
        let may_save = match grant {
            Grant::Kept { save } => save,
            Grant::Proven { save, tasks } => {
                proven_may(&args, save, tasks.as_deref())?;
                return Ok((args, caller));
            }
        };
        // Working in the reading room writes records here, so it asks the grant saving asks.
        if matches!(args[0].as_str(), "save" | "work" | "task") && !may_save {
            return Err(format!("this caller may not {} here: the library's owner grants saving with a pass issued with --save \
(benedict gate pass add NAME --save) or to a being kept by its key (benedict gate keys save NAME)",
                args[0]));
        }
        Ok((args, caller))
    };
    let reply = match admitted(&request, near).and_then(granted) {
        Ok((args, caller)) => match caller.split_once('\u{0}') {
            // The verifier's lease goes beside the command's answer.
            Some((caller, lease)) => {
                let mut v = run_one(&args, caller, proven);
                if v.is_object() {
                    v["lease"] = serde_json::from_str(lease).unwrap_or(Value::Null);
                }
                v
            }
            None => run_one(&args, &caller, proven),
        },
        Err(e) => json!({ "error": e }),
    };
    answer(&mut stream, &reply);
}

/// `benedict gate --listen ADDRESS`
pub fn run(args: &[String]) -> Result<()> {
    match args {
        [flag, address] if flag == "--listen" && crate::sandbox::wanted() => {
            std::process::exit(crate::sandbox::again(&["gate", "--listen", address])?)
        }
        [flag, address] if flag == "--listen" => listen(address),
        [cmd, rest @ ..] if cmd == "pass" => pass(rest),
        [cmd, rest @ ..] if cmd == "keys" => keys(rest),
        [cmd] if cmd == "key" => show_key(),
        // A command for a library that runs elsewhere, sent through its gate (its pass, or the client's signer).
        [cmd, key, name, rest @ ..] if cmd == "send" => {
            let config = std::env::var("LIBRARY_CONFIG").unwrap_or_else(|_| "library.json".into());
            match crate::local::send_at_gate(std::path::Path::new(&config), key, name, rest.to_vec())? {
                Some(answer) => {
                    crate::out::line(answer);
                    Ok(())
                }
                None => Err(format!("{key} has no gate in {config}")),
            }
        }
        _ => Err(USAGE.into()),
    }
}

/// The room service opens the gate beside its socket when LIBRARY_GATE names an address, so a
/// library stays one container. A gate that cannot open tries again; the room keeps serving.
pub fn open_beside_room() {
    let Some(address) = std::env::var("LIBRARY_GATE").ok().filter(|a| !a.trim().is_empty()) else {
        return;
    };
    std::thread::spawn(move || loop {
        if let Err(e) = listen(&address) {
            eprintln!("{e}; trying again in 5 s");
        }
        std::thread::sleep(Duration::from_secs(5));
    });
}

fn listen(address: &str) -> Result<()> {
    let listener = TcpListener::bind(address).map_err(|e| format!("gate {address}: {e}"))?;
    // The address it holds: with port 0 the system picks a free one, and this line names it.
    let bound = listener.local_addr().map_or_else(|_| address.to_string(), |a| a.to_string());
    eprintln!("gate ready on {bound}: search, read and the commands a pass or a proven being is allowed");
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_OPEN {
            open.fetch_sub(1, Ordering::SeqCst);
            let mut stream = stream;
            answer(
                &mut stream,
                &json!({"error": "the library is busy; try again"}),
            );
            continue;
        }
        let open = Arc::clone(&open);
        std::thread::spawn(move || {
            handle(stream);
            open.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caller_waits_until_a_place_is_free() {
        let turns = Turns { free: Mutex::new(1), freed: Condvar::new() };
        let first = turns.take();
        std::thread::scope(|s| {
            let second = s.spawn(|| drop(turns.take()));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!second.is_finished(), "the only place was taken");
            drop(first);
            second.join().unwrap();
        });
        assert_eq!(*turns.free.lock().unwrap(), 1);
    }

    fn ok(v: Value) -> Vec<String> {
        allowed(&v).unwrap()
    }

    #[test]
    fn search_and_read_with_their_options_are_allowed() {
        assert_eq!(
            ok(json!({"cmd":"search","args":["--top","5","--question","환불 기한","refund"]})),
            ["search", "--top", "5", "--question", "환불 기한", "refund"]
        );
        assert_eq!(
            ok(json!({"cmd":"read","args":["--pages","1-3","shelf:보고서.pdf"]})),
            ["read", "--pages", "1-3", "shelf:보고서.pdf"]
        );
        assert_eq!(
            ok(json!({"cmd":"read","args":["entities/refund.md"]})),
            ["read", "entities/refund.md"]
        );
        // A central search hands the question's vector along.
        assert_eq!(
            ok(json!({"cmd":"search","args":["--top","3","--vector","m:0000803f","refund"]})),
            ["search", "--top", "3", "--vector", "m:0000803f", "refund"]
        );
        assert_eq!(ok(json!({"cmd":"families","args":[]})), ["families"]);
        assert_eq!(ok(json!({"cmd":"families","args":["--library","main"]})), ["families", "--library", "main"]);
    }

    #[test]
    fn a_result_larger_than_the_pipe_buffer_comes_back_whole() {
        let script =
            r#"printf '{"text":"'; head -c 200000 /dev/zero | tr '\0' x; printf '"}'"#.to_owned();
        let reply = run_program(std::path::Path::new("sh"), &["-c".into(), script], "", None, false);
        assert_eq!(reply["text"].as_str().map(str::len), Some(200_000));
    }

    #[test]
    fn a_refused_command_returns_its_own_error() {
        let script = r#"printf '{"error":"empty shelf path"}' >&2; exit 2"#.to_owned();
        let reply = run_program(std::path::Path::new("sh"), &["-c".into(), script], "", None, false);
        assert_eq!(reply["error"], "empty shelf path");
    }


    #[test]
    fn a_being_request_goes_to_the_verifier_and_a_pass_request_the_pass_way() {
        // No verifier in a test's environment unless set: a being request is refused for want of one.
        if std::env::var_os("LIBRARY_GATE_VERIFY_CMD").is_none() {
            let err = admitted(&json!({"being":{"name":"nobody-here","signature":"00","session_signature":"00"},"cmd":"search","args":["x"]}), true).unwrap_err();
            assert!(err.contains("passes only"), "{err}");
        }
        let err = admitted(&json!({"token":"x","cmd":"search","args":["x"]}), true).unwrap_err();
        assert!(!err.contains("verifier"), "{err}");
    }

    #[test]
    fn a_new_name_is_kept_from_this_computer_and_from_others_only_when_the_owner_opened_the_keys() {
        assert!(may_keep_new(true, false));
        assert!(!may_keep_new(false, false));
        assert!(may_keep_new(false, true));
    }

    #[test]
    fn hex_goes_both_ways_and_refuses_what_is_not_hex() {
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])), Some(vec![0, 1, 254, 255]));
        assert_eq!(unhex("0"), None);
        assert_eq!(unhex("zz"), None);
        assert_eq!(unhex("가나"), None);
    }

    #[test]
    fn a_proven_being_does_what_its_verifier_lets_it_and_nothing_else() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for (save, tasks) in [(false, None), (true, Some("guest-"))] {
            assert!(proven_may(&words(&["search", "ferry"]), save, tasks).is_ok());
            assert!(proven_may(&words(&["read", "entities/ferry.md"]), save, tasks).is_ok());
            for refused in [
                &["search", "--library", "harbor", "ferry"][..],
                &["read", "--library", "harbor", "entities/plan.md"],
                &["work", "list"],
                &["families"],
                &["notes", "list"],
                &["task", "put", "M12", "slot", "v"],
                &["task", "open", "guest-ferry"],
                &["save", "--refs", "harbor:entities/plan.md", "q", "a"],
            ] {
                assert!(proven_may(&words(refused), save, tasks).is_err(), "{refused:?} save={save}");
            }
        }
        for written in [&["save", "q", "a"][..], &["task", "put", "guest-ferry", "slot", "v"], &["task", "get", "guest-ferry", "k"]] {
            assert!(proven_may(&words(written), false, None).unwrap_err().contains("did not let it"), "{written:?}");
            assert!(proven_may(&words(written), true, Some("guest-")).is_ok(), "{written:?}");
        }
        assert!(proven_may(&words(&["save", "--refs", "entities/ferry.md, shelf:a.pdf", "q", "a"]), true, None).is_ok());
    }

    #[test]
    fn a_verifier_that_gives_no_prefix_opens_no_room() {
        let none = Grant::Proven { save: false, tasks: None };
        for may in [json!(null), json!({}), json!({"save": "true", "tasks": ""}), json!({"tasks": " "}), json!({"tasks": true})] {
            assert_eq!(Grant::proven(&may), none, "{may}");
        }
        assert_eq!(Grant::proven(&json!({"save": true, "tasks": "guest-"})), Grant::Proven { save: true, tasks: Some("guest-".into()) });
    }

    #[test]
    fn anything_beside_search_read_and_save_is_refused() {
        // Save passes this shape check; whether the caller may save is the grant's to say (handle).
        assert_eq!(ok(json!({"cmd":"save","args":["--query","q","Q","A"]})), ["save", "--query", "q", "Q", "A"]);
        for bad in [
            json!({"cmd":"save","args":["q"]}),
            json!({"cmd":"save","args":["--file","x","q","a"]}),
            json!({"cmd":"save","args":["q","a","b"]}),
            json!({"cmd":"room","args":["ping"]}),
            json!({"cmd":"search","args":["--config","/etc/passwd","x"]}),
            json!({"cmd":"search","args":["--web","x"]}),
            json!({"cmd":"search","args":["--top"]}),
            json!({"cmd":"search","args":["--","x"]}),
            json!({"cmd":"search","args":["-h"]}),
            json!({"cmd":"search","args":[]}),
            json!({"cmd":"families","args":["x"]}),
            json!({"cmd":"families","args":["--config","/etc/passwd"]}),
            json!({"cmd":"search","args":["a\nb"]}),
            json!({"cmd":"search","args":[1]}),
            json!({"cmd":"search"}),
            json!(["search", "x"]),
        ] {
            assert!(allowed(&bad).is_err(), "allowed {bad}");
        }
    }
}
