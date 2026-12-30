//! A room that keeps its library itself (`LIBRARY_CARE=1`, set by the one-line installer). On a computer of one's own there
//! is no librarian container: the room runs the librarian's cycle beside its requests, so a document that is written,
//! changed or deleted is found without a command, and it starts the embedding server the installer put there.
use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

/// Whether the librarian runs inside the room. It then prints nothing, and goes on by itself while documents wait for
/// their vectors instead of at the next day's cycle.
static INSIDE: AtomicBool = AtomicBool::new(false);
pub(crate) fn inside() -> bool {
    INSIDE.load(Ordering::Relaxed)
}

/// Whether this library is kept on a computer of one's own. The room and the librarian beside it both answer this from the
/// setting they share, so they keep the same vectors; `inside` is true in the room alone.
pub(crate) fn own() -> bool {
    std::env::var("LIBRARY_CARE").is_ok_and(|v| v == "1")
}

/// The embedding server takes a few seconds to read its model; without it the first cycle makes no vectors.
const READY: Duration = Duration::from_secs(60);
/// A cycle that failed is tried again after this long.
const AGAIN: Duration = Duration::from_secs(60);

/// How long one cycle embeds, a minute (`LIBRARY_EMBED_SECONDS`): search by meaning begins with what it covers, the
/// whole documents and the beginnings of long ones first.
pub(crate) fn embed_for() -> Duration {
    seconds("LIBRARY_EMBED_SECONDS", 60)
}

/// The rest before the next cycle while documents wait for their vectors, ten minutes (`LIBRARY_EMBED_REST`): a minute of
/// embedding in ten keeps the computer free for its other work.
pub(crate) fn embed_rest() -> Duration {
    seconds("LIBRARY_EMBED_REST", 600)
}

fn seconds(name: &str, default: u64) -> Duration {
    Duration::from_secs(std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default))
}

/// Asks for the next cycle after the rest; one ask waits at a time.
pub(crate) fn after_rest(ask: fn()) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if WAITING.swap(true, Ordering::SeqCst) {
        return;
    }
    let rest = embed_rest();
    thread::spawn(move || {
        thread::sleep(rest);
        WAITING.store(false, Ordering::SeqCst);
        ask();
    });
}

pub(crate) fn start(config: &Path) {
    if !own() {
        return;
    }
    INSIDE.store(true, Ordering::Relaxed);
    let config = config.to_owned();
    thread::spawn(move || {
        embedder();
        // One planned cycle a day; a changed document starts one between them (librarian.rs).
        let args: Vec<String> = ["--iterations", "1000000", "--interval", "86400"].map(String::from).to_vec();
        loop {
            if let Err(e) = crate::librarian::run(&config, None, &args) {
                eprintln!("{}", serde_json::json!({"care": e}));
            }
            thread::sleep(AGAIN);
        }
    });
}

/// Starts the program `LIBRARY_EMBED_SERVER` names with its arguments, one a line in the file, and waits until it answers.
/// The server ends with the room. A server that already listens there is used as it is.
fn embedder() {
    let Some(file) = std::env::var_os("LIBRARY_EMBED_SERVER") else { return };
    let Some(address) = crate::embed::url().and_then(|u| u.trim_start_matches("http://").trim_end_matches('/').to_socket_addrs().ok()?.next())
    else {
        return;
    };
    if TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok() {
        return;
    }
    let Ok(line) = std::fs::read_to_string(&file) else {
        eprintln!("{}", serde_json::json!({"care": format!("{}: not readable", Path::new(&file).display())}));
        return;
    };
    let words: Vec<&str> = line.lines().filter(|l| !l.is_empty()).collect();
    if let Err(e) = hold(&words) {
        return eprintln!("{}", serde_json::json!({"care": format!("embedding server: {e}")}));
    }
    let began = Instant::now();
    while began.elapsed() < READY && !answers(&address) {
        thread::sleep(Duration::from_millis(250));
    }
}

/// The shell in between holds the server and ends it when the room is gone, also when the room was killed: its standard
/// input closes then.
#[cfg(unix)]
fn hold(words: &[&str]) -> Result<(), String> {
    let mut child = Command::new("/bin/sh")
        .args(["-c", r#""$@" >/dev/null 2>&1 </dev/null & server=$!; trap 'kill $server' TERM INT; cat >/dev/null; kill $server"#, "embedder"])
        .args(words)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    // The pipe stays open as long as the room lives.
    std::mem::forget(child.stdin.take());
    Ok(())
}

/// The server is in a job that ends it when the room's handle closes, also when the room was killed. It has no window and
/// gives way to other programs.
#[cfg(windows)]
fn hold(words: &[&str]) -> Result<(), String> {
    use std::{
        mem::{size_of, zeroed},
        os::windows::{io::AsRawHandle, process::CommandExt},
        ptr::null,
    };
    use windows_sys::Win32::System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW},
    };
    let (program, args) = words.split_first().ok_or("no program is named")?;
    let mut child = Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    // SAFETY: the job's handle is left open on purpose; Windows closes it when this process ends.
    let held = unsafe {
        let job = CreateJobObjectW(null(), null());
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        !job.is_null()
            && SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as _, size) != 0
            && AssignProcessToJobObject(job, child.as_raw_handle() as _) != 0
    };
    if !held {
        let e = std::io::Error::last_os_error();
        let _ = child.kill();
        return Err(format!("the job that ends it with the room: {e}"));
    }
    Ok(())
}

/// llama-server listens before its model is read, and says 200 to /health after.
fn answers(address: &std::net::SocketAddr) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(address, Duration::from_secs(1)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut answer = [0; 12];
    write!(stream, "GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").is_ok()
        && stream.read_exact(&mut answer).is_ok()
        && answer.ends_with(b"200")
}

