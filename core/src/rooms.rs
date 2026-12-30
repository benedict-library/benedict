//! A project-local Unix socket serves the rooms; on Windows a loopback port does, named in the
//! same file with a token (see `ipc`). Every event is appended to the
//! day's transcript on the shelf first, then kept in that room's memory window.
//! Only records an agent stores reach the database; the transcript keeps the rest.
use crate::records;
use chrono::{Days, Local, SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// Room windows share half of the container's memory limit; without a readable
// limit they share half of 512 MiB. Each event is one JSON byte buffer.
const FALLBACK_BUDGET: usize = 256 * 1024 * 1024;
// A single event larger than this keeps an excerpt and its transcript line.
const EXCERPT_BYTES: usize = 4096;
const REQUEST_LIMIT: u64 = 32 * 1024 * 1024;
pub(crate) const NOT_RUNNING: &str = "room service not running";
pub(crate) fn socket_path() -> Option<PathBuf> {
    env::var_os("LIBRARY_ROOM_SOCKET").map(PathBuf::from)
}

/// The file the room really binds for LIBRARY_ROOM_SOCKET: on Unix a short name in the user's runtime folder when
/// the path is too long for a socket.
pub(crate) fn socket_file(path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    return ipc::short(path).map_err(err);
    #[cfg(not(unix))]
    return Ok(path.to_path_buf());
}

/// The room's transport. Unix: a socket file the owner alone may open (0600).
#[cfg(unix)]
mod ipc {
    use super::{Result, err};
    use std::{
        fs,
        os::unix::fs::{FileTypeExt, PermissionsExt},
        path::Path,
    };
    pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};
    use std::{io, os::unix::ffi::OsStrExt, path::PathBuf};

    /// A socket path holds at most about a hundred bytes (sun_path). A longer one, a library in a deep folder, is
    /// reached through a short name in the user's runtime folder: the first 16 hex digits of the path's SHA-256, so
    /// the room and its clients find the same name.
    const SHORT_ENOUGH: usize = 100;

    pub fn short(path: &Path) -> io::Result<PathBuf> {
        if path.as_os_str().len() <= SHORT_ENOUGH {
            return Ok(path.to_path_buf());
        }
        use sha2::{Digest, Sha256};
        let name = format!("{:x}", Sha256::digest(path.as_os_str().as_bytes()));
        Ok(runtime_dir()?.join(format!("{}.sock", &name[..16])))
    }

    /// The user's own folder for sockets: XDG_RUNTIME_DIR/benedict when that is set, else /tmp/benedict-UID. The
    /// folder must belong to this user and admit no one else, so another account cannot take the name first.
    pub fn runtime_dir() -> io::Result<PathBuf> {
        let uid = rustix::process::geteuid().as_raw();
        let dir = match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
            Some(d) => PathBuf::from(d).join("benedict"),
            None => PathBuf::from(format!("/tmp/benedict-{uid}")),
        };
        if let Err(e) = fs::create_dir(&dir)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        let meta = fs::symlink_metadata(&dir)?;
        use std::os::unix::fs::MetadataExt;
        if !meta.is_dir() || meta.uid() != uid {
            return Err(io::Error::other(format!("{} is not this user's folder", dir.display())));
        }
        if meta.mode() & 0o077 != 0 {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(dir)
    }

    pub fn connect(path: &Path) -> std::io::Result<Stream> {
        Stream::connect(short(path)?)
    }

    /// Bind the socket; a stale socket left by a stopped service is replaced.
    pub fn bind(path: &Path) -> Result<(Listener, String)> {
        let path = &short(path).map_err(err)?;
        if let Ok(meta) = fs::symlink_metadata(path) {
            if !meta.file_type().is_socket() {
                return Err("room socket path is occupied by another file".into());
            }
            if Stream::connect(path).is_ok() {
                return Err("room socket is in use".into());
            }
            fs::remove_file(path).map_err(err)?;
        }
        let listener = Listener::bind(path).map_err(err)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(err)?;
        Ok((listener, String::new()))
    }

    /// File permissions already admit only the owner.
    pub fn admit(_stream: &mut Stream, _token: &str) -> Result<()> {
        Ok(())
    }
}

/// The room's transport. Windows: the standard library has no Unix socket, so the service listens on
/// a loopback port and writes "benedict-room 127.0.0.1:PORT TOKEN" to the socket path in the library folder.
/// Client and room prove to each other that they know the token (`connect`), so only an account that can
/// read the library folder reaches the room. Keep that folder in the user's profile: the file takes the
/// folder's access list.
#[cfg(windows)]
mod ipc {
    use super::{Result, err};
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        hash::{BuildHasher, Hasher},
        io::{self, Read, Write},
        net::SocketAddr,
        path::Path,
        time::Duration,
    };
    pub use std::net::{TcpListener as Listener, TcpStream as Stream};
    const MARK: &str = "benedict-room";
    /// The handshake's wait: a connection that sends nothing holds the room no longer than this.
    const HANDSHAKE: Duration = Duration::from_secs(2);

    fn address(path: &Path) -> io::Result<(SocketAddr, String)> {
        let text = fs::read_to_string(path)?;
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid room address file");
        let mut words = text.split_whitespace();
        if words.next() != Some(MARK) {
            return Err(invalid());
        }
        let addr: SocketAddr = words.next().and_then(|a| a.parse().ok()).ok_or_else(invalid)?;
        let token = words.next().ok_or_else(invalid)?.to_string();
        if !addr.ip().is_loopback() {
            return Err(invalid());
        }
        Ok((addr, token))
    }

    /// A random hex word. Each RandomState is keyed from the operating system's random source once per thread
    /// (128 bits), so words drawn here are unpredictable to another process.
    fn random() -> String {
        (0..2)
            .map(|i: u64| {
                let mut h = std::collections::hash_map::RandomState::new().build_hasher();
                h.write_u64(i);
                format!("{:016x}", h.finish())
            })
            .collect()
    }

    /// What one side shows to prove it knows the token without sending it.
    fn proof(token: &str, side: &str, nonce: &str) -> String {
        format!("{:x}", Sha256::digest(format!("{token}\n{side}\n{nonce}").as_bytes()))
    }

    /// Compare in time that does not depend on where the first difference is.
    fn same(a: &str, b: &str) -> bool {
        a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
    }

    /// One handshake line, read one byte at a time so the packet after it stays unread.
    fn line(stream: &mut Stream) -> io::Result<String> {
        let mut said = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            stream.read_exact(&mut byte)?;
            if byte[0] == b'\n' {
                break;
            }
            if said.len() >= 160 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "room handshake line too long"));
            }
            said.push(byte[0]);
        }
        String::from_utf8(said).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid room handshake"))
    }

    /// Both sides prove they know the token before a request is sent: the client checks that the program on the
    /// port is this library's room (a stale address file may name a port another program took), and the room
    /// checks the client. The token itself never crosses the connection.
    pub fn connect(path: &Path) -> io::Result<Stream> {
        let (addr, token) = address(path)?;
        let mut stream = Stream::connect(addr)?;
        stream.set_read_timeout(Some(HANDSHAKE))?;
        let mine = random();
        stream.write_all(format!("{mine}\n").as_bytes())?;
        let reply = line(&mut stream)?;
        let (theirs, shown) = reply
            .split_once(' ')
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid room handshake"))?;
        if !same(shown, &proof(&token, "room", &mine)) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "the program on the room port is not this library's room",
            ));
        }
        stream.write_all(format!("{}\n", proof(&token, "client", theirs)).as_bytes())?;
        stream.set_read_timeout(None)?;
        Ok(stream)
    }

    /// The caller holds the service lock, so an address file left here belongs to a stopped service.
    pub fn bind(path: &Path) -> Result<(Listener, String)> {
        if fs::symlink_metadata(path).is_ok() {
            if address(path).is_err() {
                return Err("room socket path is occupied by another file".into());
            }
            fs::remove_file(path).map_err(err)?;
        }
        let listener = Listener::bind("127.0.0.1:0").map_err(err)?;
        let addr = listener.local_addr().map_err(err)?;
        let token = random() + random().as_str();
        crate::files::atomic(path, format!("{MARK} {addr} {token}\n").as_bytes(), true)?;
        Ok((listener, token))
    }

    /// The room's side of the handshake; a client that says nothing is let go after a short wait.
    pub fn admit(stream: &mut Stream, token: &str) -> Result<()> {
        stream.set_read_timeout(Some(HANDSHAKE)).map_err(err)?;
        let theirs = line(stream).map_err(err)?;
        let mine = random();
        stream
            .write_all(format!("{mine} {}\n", proof(token, "room", &theirs)).as_bytes())
            .map_err(err)?;
        if !same(&line(stream).map_err(err)?, &proof(token, "client", &mine)) {
            return Err("room token mismatch".into());
        }
        stream.set_read_timeout(None).map_err(err)
    }
}

fn packet(stream: impl std::io::Read, limit: u64) -> Result<Value> {
    let mut data = Vec::new();
    BufReader::new(stream)
        .take(limit + 1)
        .read_until(b'\n', &mut data)
        .map_err(err)?;
    if data.len() as u64 > limit {
        return Err("room packet exceeds size limit".into());
    }
    if !data.ends_with(b"\n") {
        return Err("incomplete room packet".into());
    }
    serde_json::from_slice(&data).map_err(err)
}

fn write_packet(stream: &mut ipc::Stream, v: &Value) -> Result<()> {
    serde_json::to_writer(&mut *stream, v).map_err(err)?;
    stream.write_all(b"\n").map_err(err)
}

/// One request to the room and its answer. What is to be kept (a record, a task, a variable) is waited for until the room
/// answers or closes the connection. A search keeps nothing and can be asked again: it is waited for while the room
/// answers a ping, so a room that hangs does not hold the caller for good.
pub(crate) fn request(path: &Path, message: Value) -> Result<Value> {
    let mut stream = ipc::connect(path)
        .map_err(|e| format!("{NOT_RUNNING}: connect {}: {e}", path.display()))?;
    write_packet(&mut stream, &message)?;
    let mut response = if matches!(message["op"].as_str(), Some("search" | "embed")) {
        stream.set_read_timeout(Some(crate::alive::BEAT)).map_err(err)?;
        let ping = json!({"op":"ping","project":message["project"]});
        packet(crate::alive::Patient::new(&stream, || answers(path, &ping)), REQUEST_LIMIT * 2)
            .map_err(|e| if e.contains(crate::alive::GONE) { format!("the room {e}") } else { e })?
    } else {
        packet(&stream, REQUEST_LIMIT * 2)?
    };
    if let Some(reason) = response["error"].as_str() {
        return Err(reason.to_string());
    }
    response
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| "invalid room response".into())
}

/// Whether the room answers a ping with anything: one that still loads an index is there too.
fn answers(path: &Path, ping: &Value) -> bool {
    let heard = || -> Result<Value> {
        let mut stream = ipc::connect(path).map_err(err)?;
        stream.set_read_timeout(Some(crate::alive::BEAT)).map_err(err)?;
        write_packet(&mut stream, ping)?;
        packet(&stream, REQUEST_LIMIT)
    };
    heard().is_ok()
}

/// The folder that holds library.json also holds the shelf transcripts and golden files.
/// Without LIBRARY_CONFIG the room socket's folder is used, then the working folder.
pub(crate) fn data_dir() -> PathBuf {
    let config = env::var_os("LIBRARY_CONFIG")
        .map(PathBuf::from)
        .or_else(|| socket_path().map(|s| s.with_file_name("library.json")))
        .unwrap_or_else(|| PathBuf::from("library.json"));
    let config = std::path::absolute(&config).unwrap_or(config);
    config
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn transcripts_dir() -> PathBuf {
    data_dir().join("shelf").join("transcripts")
}

pub(crate) fn day_folder(days_ago: u64) -> String {
    (Local::now().date_naive() - Days::new(days_ago))
        .format("%y%m%d")
        .to_string()
}

fn budget() -> usize {
    fs::read_to_string("/sys/fs/cgroup/memory.max")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|limit| limit / 2)
        .unwrap_or(FALLBACK_BUDGET)
}

fn name_part(value: &str, what: &str) -> Result<()> {
    if value.is_empty()
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!("invalid {what} name for a transcript"));
    }
    Ok(())
}

#[derive(Default)]
struct Window {
    events: VecDeque<Vec<u8>>,
    bytes: usize,
    evicted: u64,
}

/// Lines already in a day file and the request IDs they carry.
struct DayFile {
    lines: u64,
    requests: HashMap<String, u64>,
}

struct LiveMemory {
    rooms: HashMap<(String, String), Window>,
    bytes: usize,
    budget: usize,
    files: HashMap<String, DayFile>,
    search: Arc<crate::search_room::SearchRoom>,
}

impl LiveMemory {
    fn new() -> Self {
        LiveMemory {
            rooms: HashMap::new(),
            bytes: 0,
            budget: budget(),
            files: HashMap::new(),
            search: Default::default(),
        }
    }

    fn remember(&mut self, library: &str, room: &str, event: &Value) -> Result<()> {
        let mut data = serde_json::to_vec(event).map_err(err)?;
        if data.len() > EXCERPT_BYTES.max(self.budget / 4) {
            let text = String::from_utf8_lossy(&data);
            let cut: String = text.chars().take(EXCERPT_BYTES).collect();
            data = serde_json::to_vec(
                &json!({"excerpt":cut,"bytes":data.len(),"turn":event["turn"]}),
            )
            .map_err(err)?;
        }
        let key = (library.to_owned(), room.to_owned());
        self.bytes += data.len();
        let window = self.rooms.entry(key.clone()).or_default();
        window.bytes += data.len();
        window.events.push_back(data);
        // Evict this room's oldest events first; a room never loses its newest one.
        while self.bytes > self.budget {
            let room = if self.rooms[&key].events.len() > 1 {
                key.clone()
            } else {
                match self
                    .rooms
                    .iter()
                    .filter(|(k, w)| **k != key && !w.events.is_empty())
                    .max_by_key(|(_, w)| w.bytes)
                {
                    Some((k, _)) => k.clone(),
                    None => break,
                }
            };
            let window = self.rooms.get_mut(&room).unwrap();
            if let Some(old) = window.events.pop_front() {
                window.bytes -= old.len();
                window.evicted += 1;
                self.bytes -= old.len();
            }
        }
        Ok(())
    }

    fn list(&self, library: &str, room: &str) -> Result<Vec<Value>> {
        self.rooms
            .get(&(library.to_owned(), room.to_owned()))
            .map(|w| {
                w.events
                    .iter()
                    .map(|data| serde_json::from_slice(data).map_err(err))
                    .collect()
            })
            .unwrap_or_else(|| Ok(vec![]))
    }

    fn day_file(&mut self, relative: &str) -> Result<&mut DayFile> {
        if !self.files.contains_key(relative) {
            let mut file = DayFile {
                lines: 0,
                requests: HashMap::new(),
            };
            match fs::read_to_string(transcripts_dir().join(relative)) {
                Ok(content) => {
                    for line in content.lines() {
                        file.lines += 1;
                        if let Some(id) = serde_json::from_str::<Value>(line)
                            .ok()
                            .and_then(|v| v["request"].as_str().map(str::to_owned))
                            .filter(|id| !id.is_empty())
                        {
                            file.requests.insert(id, file.lines);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => {}
                Err(e) => return Err(format!("transcript {relative}: {e}")),
            }
            self.files.insert(relative.to_owned(), file);
        }
        Ok(self.files.get_mut(relative).unwrap())
    }

    /// Append one event to today's transcript before anything else sees it.
    /// A request ID already written today or yesterday returns its earlier line.
    fn transcribe(&mut self, library: &str, room: &str, event: Value) -> Result<(Value, bool)> {
        let (event, duplicate) = self.write_turn(library, room, event)?;
        if !duplicate {
            self.remember(library, room, &event)?;
        }
        Ok((event["turn"].clone(), duplicate))
    }

    fn write_turn(&mut self, library: &str, room: &str, mut event: Value) -> Result<(Value, bool)> {
        name_part(library, "library")?;
        name_part(room, "room")?;
        let request = event["request"].as_str().unwrap_or("").to_owned();
        if !request.is_empty() {
            for days_ago in [0, 1] {
                let relative = format!("{}/{library}-{room}.jsonl", day_folder(days_ago));
                if let Some(line) = self.day_file(&relative)?.requests.get(&request) {
                    return Ok((json!({"turn":{"file":relative,"line":line}}), true));
                }
            }
        }
        let day = day_folder(0);
        let relative = format!("{day}/{library}-{room}.jsonl");
        let folder = transcripts_dir().join(&day);
        fs::create_dir_all(&folder).map_err(|e| format!("transcript {}: {e}", folder.display()))?;
        let state = self.day_file(&relative)?;
        let line = state.lines + 1;
        event["turn"] = json!({"file":relative,"line":line});
        let mut bytes = serde_json::to_vec(&event).map_err(err)?;
        bytes.push(b'\n');
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(transcripts_dir().join(&relative))
            .map_err(|e| format!("transcript {relative}: {e}"))?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_data())
            .map_err(|e| format!("transcript {relative}: {e}"))?;
        let state = self.day_file(&relative)?;
        state.lines = line;
        if !request.is_empty() {
            state.requests.insert(request, line);
        }
        Ok((event, false))
    }

    fn usage(&self) -> Value {
        let mut rooms: Vec<Value> = self
            .rooms
            .iter()
            .map(|((library, room), w)| {
                json!({"library":library,"room":room,"events":w.events.len(),
                       "bytes":w.bytes,"evicted":w.evicted})
            })
            .collect();
        rooms.sort_by_key(|r| (r["library"].to_string(), r["room"].to_string()));
        json!({"budget":self.budget,"bytes":self.bytes,"rooms":rooms})
    }

    fn handle(&mut self, project: &str, mut msg: Value) -> Result<Value> {
        // The transcript line is written before the database row, so a secret value is taken out before both.
        if matches!(msg["op"].as_str(), Some("append" | "store")) {
            for key in ["text", "question", "query", "answer", "source"] {
                if let Some(kept) = msg[key].as_str().map(crate::secrets::mask) {
                    msg[key] = json!(kept);
                }
            }
        }
        let text = |key: &str| msg[key].as_str().ok_or_else(|| format!("missing {key}"));
        let optional = |key: &str| msg[key].as_str().unwrap_or("");
        if text("project")? != project {
            return Err("room belongs to another project".into());
        }
        let at = || Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
        match text("op")? {
            "ping" => {
                // Ready means searches are answered: not while a library's first index still loads.
                let loading = self.search.loading();
                if !loading.is_empty() {
                    return Err(format!(
                        "the search room is still loading the index of {}",
                        loading.join(", ")
                    ));
                }
                Ok(json!({"project":project,"ready":true,"version":env!("CARGO_PKG_VERSION"),
                                "memory":self.usage()}))
            }
            "append" => {
                let (library, room) = (text("library")?, text("room")?);
                let event = json!({"at":at(),"session":optional("session"),
                    "request":optional("request"),"role":text("role")?,"text":text("text")?});
                let (turn, duplicate) = self.transcribe(library, room, event)?;
                Ok(json!({"turn":turn,"duplicate":duplicate}))
            }
            "store" => {
                let (library, room) = (text("library")?, text("room")?);
                let extra = records::Extra {
                    session: optional("session"),
                    turns: optional("turns"),
                    kind: if optional("kind").is_empty() {
                        "event"
                    } else {
                        optional("kind")
                    },
                };
                let event = json!({"at":at(),"session":extra.session,"agent":optional("agent"),"role":extra.kind,
                    "question":text("question")?,"query":text("query")?,"answer":text("answer")?,
                    "source":text("source")?,"turns":extra.turns});
                // The transcript line comes first; memory keeps it with the database ID.
                let (mut event, _) = self.write_turn(library, room, event)?;
                let saved = records::persist(
                    library,
                    room,
                    text("question")?,
                    text("query")?,
                    text("answer")?,
                    text("source")?,
                    &extra,
                    optional("agent"),
                )?;
                event["id"] = saved["id"].clone();
                self.remember(library, room, &event)?;
                Ok(saved)
            }
            "memory" => Ok(
                json!({"project":project,"library":text("library")?,"room":text("room")?,
                                "records":self.list(text("library")?,text("room")?)?}),
            ),
            _ => Err("unknown room operation".into()),
        }
    }
}

/// A search, or a question's vector: neither touches the rooms' windows, so any number of them run beside each other
/// and beside the other requests. One at a time, eight searches that came together over 98,864 documents took 8.3 s,
/// and one alone 1.4 s.
fn look(search: &crate::search_room::SearchRoom, project: &str, msg: &Value) -> Result<Value> {
    let text = |key: &str| msg[key].as_str().ok_or_else(|| format!("missing {key}"));
    if text("project")? != project {
        return Err("room belongs to another project".into());
    }
    // The question's vector alone, made once by a central search for every library it reads.
    if text("op")? == "embed" {
        let url = crate::embed::url().ok_or("search by meaning is not configured")?;
        let query = crate::embed::query_text(text("query")?);
        let mut vectors = crate::embed::question(&url, query)?;
        return Ok(json!({"model": crate::embed::model(), "vector": vectors.remove(0)}));
    }
    let top = msg["top"]
        .as_u64()
        .filter(|n| *n >= 1)
        .ok_or("top must be at least 1")?;
    let given = msg["query_model"].as_str().zip(msg["query_vector"].as_array()).map(|(model, v)| {
        (model.to_owned(), v.iter().filter_map(Value::as_f64).map(|x| x as f32).collect::<Vec<f32>>())
    });
    search.search(
        Path::new(text("config")?),
        text("library")?,
        text("query")?,
        top as usize,
        msg["vector"].as_bool().unwrap_or(false),
        given.as_ref(),
    )
}

/// glibc gives threads heaps of their own and keeps what each let go. With a thread for each client the central room
/// grew from 1 GB to its limit of 3 GB in twenty minutes; with one heap it stays at 1 GB and answers as fast.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn one_heap() {
    unsafe extern "C" {
        fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
    }
    const M_ARENA_MAX: std::ffi::c_int = -8;
    // SAFETY: mallopt only sets a number inside the allocator, before the room starts its threads.
    unsafe { mallopt(M_ARENA_MAX, 1) };
}

fn serve(path: &Path) -> Result<()> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    one_heap();
    let project = records::project()?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(err)?;
    let mut lock_name = path.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_name)
        .map_err(err)?;
    lock.try_lock()
        .map_err(|_| "room service already running".to_string())?;
    let (listener, token) = ipc::bind(path)?;
    crate::gate::open_beside_room();
    let memory = LiveMemory::new();
    let search = Arc::clone(&memory.search);
    // The search room loads each library's index in the background as the service starts.
    if let Some(config) = env::var_os("LIBRARY_CONFIG") {
        search.preload(Path::new(&config));
        crate::care::start(Path::new(&config));
    }
    let shared = Arc::new((Mutex::new(memory), search, project, token));
    for client in listener.incoming() {
        // A client that drops before it is accepted (WSAECONNRESET on Windows) must not stop the room.
        let Ok(mut stream) = client else { continue };
        let shared = Arc::clone(&shared);
        // Each client has its own thread, so one that is slow holds no other.
        std::thread::spawn(move || {
            let (memory, search, project, token) = &*shared;
            let res = match ipc::admit(&mut stream, token)
                .and_then(|_| packet(&stream, REQUEST_LIMIT))
                .and_then(|message| match message["op"].as_str() {
                    Some("search" | "embed") => look(search, project, &message),
                    // One at a time: the transcript line, the database row and the window keep one order.
                    _ => memory.lock().unwrap_or_else(PoisonError::into_inner).handle(project, message),
                })
            {
                Ok(value) => json!({"result":value}),
                Err(error) => json!({"error":error}),
            };
            // A client disconnect after a committed write must not stop other rooms.
            let _ = write_packet(&mut stream, &res);
        });
    }
    Ok(())
}

fn task(library: &str, id: &str) -> Result<Value> {
    let entry = records::recall(library, "id", id)?;
    if entry["room"] != "meeting" || entry["query"] != "meeting/task" {
        return Err("not a meeting task".into());
    }
    Ok(entry)
}

/// The shelf of one library: its root, how many originals it holds and whether it holds none (`room ping --shelf`).
fn shelf_check(library: &str) -> Value {
    let config = std::env::var("LIBRARY_CONFIG").unwrap_or_else(|_| "library.json".into());
    let found = (|| -> Result<Option<(Value, u64)>> {
        let reg = crate::local::Registry::open(Path::new(&config))?;
        let key = reg.key(Some(library))?.to_owned();
        let Some(root) = reg.shelf(&key)? else { return Ok(None) };
        let mut originals = 0u64;
        crate::shelf::each_file(&root, &["*".to_string()], &mut |_, _, _| originals += 1)
            .map_err(|e| format!("{}: {e}", root.text().unwrap_or_default()))?;
        // One folder shows as its path, named folders as name → path.
        let shown = match &root {
            crate::shelf::Shelf::Folder(path) => json!(path),
            crate::shelf::Shelf::Named(named) => json!(named.iter().map(|(n, p)| (n.clone(), json!(p))).collect::<serde_json::Map<_, _>>()),
        };
        Ok(Some((shown, originals)))
    })();
    match found {
        Ok(Some((root, originals))) => json!({"root": root, "originals": originals, "empty": originals == 0}),
        Ok(None) => json!({"root": null, "originals": 0, "empty": true}),
        Err(error) => json!({"originals": 0, "empty": true, "error": error.to_string()}),
    }
}

pub fn run(args: &[String]) -> Result<()> {
    let (cmd, args) = args
        .split_first()
        .ok_or("expected room serve, ping, memory, append, task, open, reply, dispatch or responses")?;
    let flags = match cmd.as_str() {
        "serve" => &[][..],
        "ping" => &["embedding", "shelf"][..],
        "memory" => &["room", "library"][..],
        "append" => &["room", "session", "request", "role", "text", "library"][..],
        "dispatch" => &["room", "question", "library"][..],
        "task" => &["question", "source", "library"][..],
        "open" | "responses" => &["id", "library"][..],
        "reply" => &["id", "answer", "source", "library"][..],
        _ => return Err("unknown room command".into()),
    };
    let fields = records::options(args, flags)?;
    let required = |key: &str| {
        fields
            .get(key)
            .copied()
            .ok_or_else(|| format!("missing --{key}"))
    };
    let default = records::default_library();
    let library = fields.get("library").copied().unwrap_or(&default);
    let socket = || {
        socket_path().ok_or_else(|| {
            if cmd == "serve" {
                "set LIBRARY_ROOM_SOCKET for the shared room service".to_string()
            } else {
                format!("{NOT_RUNNING}: set LIBRARY_ROOM_SOCKET")
            }
        })
    };
    // Room conversation must reach the shelf transcript, so it needs the service.
    if cmd != "serve" {
        socket()?;
    }
    let project = records::project()?;
    let note = |room: &str, role: &str, text: &str| {
        request(
            &socket()?,
            json!({"op":"append","project":project,"library":library,"room":room,
                   "role":role,"text":text}),
        )
    };
    let result = match cmd.as_str() {
        "serve" if crate::sandbox::wanted() => {
            socket()?;
            std::process::exit(crate::sandbox::again(&["room", "serve"])?)
        }
        "serve" => return serve(&socket()?),
        "append" => request(
            &socket()?,
            json!({"op":"append","project":project,"library":library,"room":required("room")?,
                   "session":fields.get("session").copied().unwrap_or(""),
                   "request":fields.get("request").copied().unwrap_or(""),
                   "role":required("role")?,"text":required("text")?}),
        )?,
        "ping" => {
            let mut answer = request(&socket()?, json!({"op":"ping","project":records::project()?}))?;
            // With --embedding check: whether the embedding server can be reached from where the room runs. A library
            // whose network cannot reach it searches by words only; the installer asks and says so. Only when asked:
            // a connection that sends nothing is not something every ping should open on the server.
            if fields.contains_key("embedding")
                && let Some(url) = crate::embed::url()
            {
                answer["embedding"] = crate::embed::reach(&url);
            }
            // With --shelf check: how many originals the library's shelf holds. An update swaps the program and keeps
            // the settings, so a shelf that was never mounted, or no longer is, would go on unnoticed; only when asked,
            // since counting walks the whole shelf.
            if fields.contains_key("shelf") {
                answer["shelf"] = shelf_check(library);
            }
            answer
        }
        "memory" => request(
            &socket()?,
            json!({"op":"memory","project":records::project()?,"library":library,"room":required("room")?}),
        )?,
        "dispatch" => {
            let room = required("room")?;
            let question = required("question")?;
            if !matches!(room, "reading" | "search" | "meeting" | "librarian")
                || question.trim().is_empty()
            {
                return Err(
                    "dispatch requires one of the four rooms and a nonempty question".into(),
                );
            }
            let thread = if room == "meeting" {
                "meeting/task"
            } else {
                ""
            };
            records::store(library, room, question, thread, "", "courier:request")?
        }
        "responses" => {
            let origin = records::recall(library, "id", required("id")?)?;
            if origin["source"] != "courier:request" {
                return Err("expected an external work request".into());
            }
            note(
                origin["room"].as_str().ok_or("invalid request room")?,
                "responses",
                &origin["id"].to_string(),
            )?;
            let id = &origin["id"];
            let thread = if origin["room"] == "meeting" && origin["query"] == "meeting/task" {
                format!("meeting/task/{id}")
            } else {
                format!("courier/request/{id}")
            };
            let source = format!("courier:result/{id}");
            let records = records::recall(library, "query", &thread)?;
            let replies: Vec<_> = records["records"]
                .as_array()
                .ok_or("invalid reply list")?
                .iter()
                .filter(|r| r["room"] == origin["room"] && r["source"] == source)
                .collect();
            json!({"request":origin,"replies":replies})
        }
        "task" => records::store(
            library,
            "meeting",
            required("question")?,
            "meeting/task",
            "",
            required("source")?,
        )?,
        "open" => {
            let id = required("id")?;
            let origin = task(library, id)?;
            note("meeting", "open", &origin["id"].to_string())?;
            let replies =
                records::recall(library, "query", &format!("meeting/task/{}", origin["id"]))?;
            let replies = replies["records"]
                .as_array()
                .ok_or("invalid meeting reply list")?
                .iter()
                .filter(|r| r["room"] == "meeting")
                .collect::<Vec<_>>();
            json!({"task":origin,"replies":replies})
        }
        "reply" => {
            let origin = task(library, required("id")?)?;
            records::store(
                library,
                "meeting",
                origin["question"].as_str().ok_or("invalid task question")?,
                &format!("meeting/task/{}", origin["id"]),
                required("answer")?,
                fields.get("source").copied().unwrap_or(""),
            )?
        }
        _ => unreachable!(),
    };
    println!("{result}");
    Ok(())
}
