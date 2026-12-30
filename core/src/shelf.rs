//! Open each original relative to an already-open shelf directory. Reject symlinks
//! in every component so an untrusted shelf cannot redirect a read during indexing.
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
};
use sys::{Kind, directory, entries, original, stat, subdir};

type Result<T> = std::result::Result<T, String>;

/// A library's shelf: one folder (`shelf_root`), or several named folders (`shelves`) each seen at `<name>/...` as a
/// Docker installation sees its mounts at `/shelf/<name>`. Named folders need no mount, so an installation without
/// Docker keeps several shelves too.
const NAMED: &str = "shelves";

#[derive(Clone, Debug, PartialEq)]
pub enum Shelf {
    Folder(PathBuf),
    Named(Vec<(String, PathBuf)>),
}

impl Shelf {
    /// Each folder with the path prefix its originals carry: "" for one folder, "<name>/" for a named one.
    fn folders(&self) -> Vec<(String, &Path)> {
        match self {
            Shelf::Folder(root) => vec![(String::new(), root.as_path())],
            Shelf::Named(named) => named.iter().map(|(n, p)| (format!("{n}/"), p.as_path())).collect(),
        }
    }

    /// The folder holding `name` and the name inside it.
    fn find<'a>(&self, name: &'a str) -> Result<(&Path, &'a str)> {
        match self {
            Shelf::Folder(root) => Ok((root, name)),
            Shelf::Named(named) => {
                let (first, rest) = name.split_once('/').ok_or("invalid shelf path")?;
                let first = compose_hangul(first);
                named
                    .iter()
                    .find(|(n, _)| *n == first)
                    .map(|(_, p)| (p.as_path(), rest))
                    .ok_or_else(|| format!("no shelf named {first}"))
            }
        }
    }

    /// The folder a path inside the shelf names: the one folder joined with it, or the named folder it starts with.
    pub fn folder(&self, name: &str) -> Option<PathBuf> {
        match self {
            Shelf::Folder(root) => Some(root.join(name)),
            Shelf::Named(named) => {
                let (first, rest) = name.split_once('/').unwrap_or((name, ""));
                named.iter().find(|(n, _)| n == first).map(|(_, p)| if rest.is_empty() { p.clone() } else { p.join(rest) })
            }
        }
    }

    /// The one folder, when the shelf is one folder (a git project's shelf is).
    pub fn root(&self) -> Option<&Path> {
        match self {
            Shelf::Folder(root) => Some(root),
            Shelf::Named(_) => None,
        }
    }

    /// The shelf as text: an index version records it, and a changed shelf rebuilds the index.
    pub fn text(&self) -> Result<String> {
        let utf8 = |p: &Path| p.to_str().map(str::to_owned).ok_or("shelf path is not UTF-8".to_string());
        match self {
            Shelf::Folder(root) => utf8(root),
            // A folder's path holds no line break, so the first line tells the two apart.
            Shelf::Named(named) => named.iter().try_fold(NAMED.to_owned(), |text, (n, p)| Ok(format!("{text}\n{n}={}", utf8(p)?))),
        }
    }
}

/// Unix: every step opens relative to the directory already open, without following a symlink.
#[cfg(unix)]
mod sys {
    use super::Result;
    use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat};
    use std::{ffi::OsStr, fs::File, path::Path};

    pub type Handle = File;
    pub enum Kind {
        Directory,
        File,
        Other,
    }
    const DIRECTORY: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    fn kind(t: FileType) -> Kind {
        match t {
            FileType::Directory => Kind::Directory,
            FileType::RegularFile => Kind::File,
            _ => Kind::Other,
        }
    }

    pub fn directory(path: &Path) -> Result<Handle> {
        open(path, DIRECTORY, Mode::empty())
            .map(File::from)
            .map_err(|_| "cannot open configured shelf".into())
    }

    pub fn subdir(dir: &Handle, name: &OsStr) -> Result<Handle> {
        openat(dir, name, DIRECTORY, Mode::empty())
            .map(File::from)
            .map_err(|_| "shelf original unavailable".into())
    }

    pub fn original(dir: &Handle, name: &OsStr) -> Result<File> {
        let fd = openat(
            dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| "shelf original unavailable")?;
        let file = File::from(fd);
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("not a regular shelf original".into());
        }
        Ok(file)
    }

    /// UTF-8 names in `dir`, each with its kind when the directory entry tells it.
    pub fn entries(dir: &Handle) -> Result<Vec<(String, Option<Kind>)>> {
        let mut out = Vec::new();
        for entry in Dir::read_from(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            // Network file stores may leave the directory entry type unknown.
            let known = match entry.file_type() {
                FileType::Unknown => None,
                t => Some(kind(t)),
            };
            out.push((name.to_owned(), known));
        }
        Ok(out)
    }

    /// Kind, size in bytes and modified time in seconds, without following a symlink.
    pub fn stat(dir: &Handle, name: &str) -> Option<(Kind, u64, i64)> {
        let s = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
        Some((kind(FileType::from_raw_mode(s.st_mode)), s.st_size as u64, s.st_mtime as i64))
    }
}

/// Windows has no directory-relative open in the standard library: each folder on the way is checked before
/// it is used and refused when it is a symbolic link or junction (Windows reports both as symlinks), and the
/// original itself is opened as the entry it is, not what a link points to, and checked on that handle. A folder
/// swapped for a junction between its check and the open is not caught, so give the shelf to readers only.
#[cfg(windows)]
mod sys {
    use super::Result;
    use std::{
        ffi::OsStr,
        fs::{self, File},
        path::{Path, PathBuf},
        time::UNIX_EPOCH,
    };

    pub type Handle = PathBuf;
    pub enum Kind {
        Directory,
        File,
        Other,
    }

    fn kind(t: fs::FileType) -> Kind {
        if t.is_symlink() {
            Kind::Other
        } else if t.is_dir() {
            Kind::Directory
        } else if t.is_file() {
            Kind::File
        } else {
            Kind::Other
        }
    }

    pub fn directory(path: &Path) -> Result<Handle> {
        match fs::symlink_metadata(path).map(|m| kind(m.file_type())) {
            Ok(Kind::Directory) => Ok(path.to_path_buf()),
            _ => Err("cannot open configured shelf".into()),
        }
    }

    pub fn subdir(dir: &Handle, name: &OsStr) -> Result<Handle> {
        let path = dir.join(name);
        match fs::symlink_metadata(&path).map(|m| kind(m.file_type())) {
            Ok(Kind::Directory) => Ok(path),
            _ => Err("shelf original unavailable".into()),
        }
    }

    pub fn original(dir: &Handle, name: &OsStr) -> Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: a link is opened as itself, so the handle shows what it is.
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x0020_0000)
            .open(dir.join(name))
            .map_err(|_| "shelf original unavailable")?;
        match kind(file.metadata().map_err(|e| e.to_string())?.file_type()) {
            Kind::File => Ok(file),
            Kind::Directory => Err("not a regular shelf original".into()),
            Kind::Other => Err("shelf original unavailable".into()),
        }
    }

    pub fn entries(dir: &Handle) -> Result<Vec<(String, Option<Kind>)>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            out.push((name, entry.file_type().ok().map(kind)));
        }
        Ok(out)
    }

    pub fn stat(dir: &Handle, name: &str) -> Option<(Kind, u64, i64)> {
        let m = fs::symlink_metadata(dir.join(name)).ok()?;
        let modified = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        Some((kind(m.file_type()), m.len(), modified))
    }
}

/// A shelf original as read: text with its SHA-256, or a non-text original
/// (PDF, office document, image) described by its size and SHA-256 so the
/// agent can open the file itself.
pub enum Original {
    Text(String, String),
    Binary(Vec<u8>, String),
}

/// Most pages one read may convert, so a reader takes the part it needs.
pub const MAX_PAGES: usize = 5;

/// Pages named by a range such as `3-5` or `1,3`; `None` when the range is malformed.
pub fn page_count(pages: &str) -> Option<usize> {
    let mut total = 0;
    for part in pages.split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (usize, usize) = (a.parse().ok()?, b.parse().ok()?);
        if a == 0 || b < a {
            return None;
        }
        total += b - a + 1;
    }
    Some(total)
}

/// Convert the requested pages of a non-text original (PDF, HWP, HWPX, DOCX, XLSX,
/// image) to Markdown with kordoc when `BENEDICT_KORDOC` names its command-line
/// script. Pages without a text layer are read with kordoc's built-in OCR.
pub fn convert(bytes: &[u8], name: &str, pages: &str) -> Result<Option<String>> {
    convert_within(bytes, name, pages, None)
}

/// `convert`, with the reader stopped when it has not answered within `wait` (READ_TIMEOUT).
pub fn convert_within(bytes: &[u8], name: &str, pages: &str, wait: Option<std::time::Duration>) -> Result<Option<String>> {
    match page_count(pages) {
        Some(n) if n <= MAX_PAGES => {}
        Some(_) => return Err(format!("read at most {MAX_PAGES} pages at a time")),
        None => return Err("pages must look like 3-5 or 1,3".into()),
    }
    // BENEDICT_READER names a script that reads the pages and the pictures on them and says why it
    // could not; BENEDICT_KORDOC alone runs kordoc's command line.
    let reader = std::env::var_os("BENEDICT_READER");
    let cli = std::env::var_os("BENEDICT_KORDOC");
    if reader.is_none() && cli.is_none() {
        return Ok(None);
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let input = dir.path().join(format!("original.{ext}"));
    let output = dir.path().join("original.md");
    std::fs::write(&input, bytes).map_err(|e| e.to_string())?;
    let mut command = match (&reader, &cli) {
        (Some(script), _) => {
            let mut c = if is_node_script(script) {
                let mut c = std::process::Command::new("node");
                c.arg(script);
                c
            } else {
                std::process::Command::new(script)
            };
            c.arg(&input).arg(pages).arg(&output);
            c
        }
        (None, Some(cli)) => {
            let mut c = std::process::Command::new("node");
            c.arg(cli).arg(&input).args(["--ocr", "-p", pages, "-o"]).arg(&output);
            c
        }
        (None, None) => return Ok(None),
    };
    command.env("HOME", std::env::temp_dir().join("benedict-kordoc"));
    let (status, stderr) = run_reader(&mut command, wait)?;
    if !status.success() {
        return Err(failure(status, &stderr));
    }
    std::fs::read_to_string(&output)
        .map(Some)
        .map_err(|_| "kordoc produced no text".into())
}


/// Run a reader; with a wait, stop it when it has not answered in time, so one original that hangs
/// does not hold the caller.
pub(crate) fn run_reader(command: &mut std::process::Command, wait: Option<std::time::Duration>) -> Result<(std::process::ExitStatus, Vec<u8>)> {
    use std::io::{Read, Seek};
    let mut err = tempfile::tempfile().map_err(|e| e.to_string())?;
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(err.try_clone().map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("kordoc: {e}"))?;
    let deadline = wait.map(|w| (std::time::Instant::now() + w, w));
    let status = loop {
        match child.try_wait().map_err(|e| format!("kordoc: {e}"))? {
            Some(status) => break status,
            None => match deadline {
                Some((at, w)) if std::time::Instant::now() >= at => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("READ_TIMEOUT: the reader gave no answer within {:.1} s", w.as_secs_f64()));
                }
                _ => std::thread::sleep(std::time::Duration::from_millis(50)),
            },
        }
    };
    let mut stderr = Vec::new();
    err.seek(std::io::SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    err.read_to_end(&mut stderr).map_err(|e| e.to_string())?;
    Ok((status, stderr))
}

fn is_node_script(path: &std::ffi::OsStr) -> bool {
    matches!(
        Path::new(path).extension().and_then(|e| e.to_str()),
        Some("mjs" | "cjs" | "js")
    )
}

/// The reader's reason (its last line on standard error) after the sentence callers already match.
fn failure(status: std::process::ExitStatus, stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    match text.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
        Some(line) => format!(
            "kordoc could not read this original: {}",
            line.chars().take(300).collect::<String>()
        ),
        // Nothing said: the reader was stopped, for example killed for memory.
        None => format!("kordoc could not read this original: the reader ended with {status}"),
    }
}

/// Compose Hangul jamo into syllables (the Hangul part of Unicode NFC). macOS and
/// some network stores keep Korean filenames decomposed; the index and the reader
/// use the composed form so the same name finds the same original.
pub fn compose_hangul(s: &str) -> String {
    const S: u32 = 0xAC00;
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    for c in s.chars() {
        let u = c as u32;
        if let Some(last) = out.last_mut() {
            let l = *last as u32;
            if (0x1100..0x1113).contains(&l) && (0x1161..0x1176).contains(&u) {
                *last = char::from_u32(S + ((l - 0x1100) * 21 + (u - 0x1161)) * 28).unwrap();
                continue;
            }
            if (S..S + 11172).contains(&l) && (l - S).is_multiple_of(28) && (0x11A8..0x11C3).contains(&u) {
                *last = char::from_u32(l + (u - 0x11A7)).unwrap();
                continue;
            }
        }
        out.push(c);
    }
    out.into_iter().collect()
}

/// The entry of `dir` whose composed name equals `part`, for a name stored decomposed.
fn composed_entry(dir: &sys::Handle, part: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    let wanted = compose_hangul(part.to_str()?);
    entries(dir).ok()?.into_iter().find_map(|(name, _)| {
        (name != wanted && compose_hangul(&name) == wanted).then(|| name.into())
    })
}

/// Originals the index could not open, so one unreadable file does not stop the rest.
#[derive(Default)]
struct Skipped {
    count: usize,
    /// A name showed `?`: the store sent names the host could not decode.
    undecoded_names: bool,
}

impl Skipped {
    fn add(&mut self, name: &str) {
        self.count += 1;
        self.undecoded_names |= name.contains('?');
    }

    fn report(&self) {
        if self.count > 0 {
            eprintln!(
                "shelf: skipped {} original(s) that could not be opened{}",
                self.count,
                if self.undecoded_names {
                    "; some names contain '?', so mount the network share with iocharset=utf8"
                } else {
                    ""
                }
            );
        }
    }
}

fn locate(root: &Path, name: &str) -> Result<File> {
    let mut dir = directory(root)?;
    let mut components = Path::new(name).components().peekable();
    while let Some(c) = components.next() {
        let Component::Normal(part) = c else {
            return Err("invalid shelf path".into());
        };
        if part.as_encoded_bytes().starts_with(b".") {
            return Err("invalid shelf path".into());
        }
        if components.peek().is_some() {
            dir = subdir(&dir, part).or_else(|e| match composed_entry(&dir, part) {
                Some(stored) => subdir(&dir, &stored),
                None => Err(e),
            })?;
        } else {
            return original(&dir, part).or_else(|e| match composed_entry(&dir, part) {
                Some(stored) => original(&dir, &stored),
                None => Err(e),
            });
        }
    }
    Err("empty shelf path".into())
}

pub fn read(shelf: &Shelf, name: &str) -> Result<(String, String)> {
    match open_original(shelf, name)? {
        Original::Text(text, hash) => Ok((text, hash)),
        Original::Binary(..) => Err("read requires a text shelf original".into()),
    }
}

/// Whether an original is no longer on the shelf: a folder on its way opens and does not list the next name. A shelf that
/// cannot be opened, or is empty as a disk that is not mounted is, says nothing about its originals.
pub fn gone(shelf: &Shelf, name: &str) -> bool {
    let Ok((root, name)) = shelf.find(name) else { return false };
    let Ok(mut dir) = directory(root) else { return false };
    let parts: Vec<&str> = name.split('/').collect();
    for (i, part) in parts.iter().enumerate() {
        let Ok(listed) = entries(&dir) else { return false };
        let wanted = compose_hangul(part);
        let Some((stored, _)) = listed.iter().find(|(n, _)| compose_hangul(n) == wanted) else {
            return i > 0 || listed.iter().any(|(n, _)| !n.starts_with('.'));
        };
        if i + 1 < parts.len() {
            match subdir(&dir, stored.as_ref()) {
                Ok(next) => dir = next,
                Err(_) => return false,
            }
        }
    }
    false
}

/// The size in bytes and modified time in seconds of one original, as `each_file` gives them.
pub fn size_and_time(shelf: &Shelf, name: &str) -> Result<(u64, i64)> {
    let (root, name) = shelf.find(name)?;
    let found = locate(root, name)?.metadata().map_err(|_| "shelf original unavailable")?;
    let time = found.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    Ok((found.len(), time.map_or(0, |d| d.as_secs() as i64)))
}

/// A mail as it arrived. Its bytes are text, but the words of it are encoded, so the reader opens it.
pub(crate) fn is_mail(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".eml")
}

pub fn open_original(shelf: &Shelf, name: &str) -> Result<Original> {
    let (root, name) = shelf.find(name)?;
    let mut bytes = Vec::new();
    locate(root, name)?
        .read_to_end(&mut bytes)
        .map_err(|_| "shelf original unavailable")?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') && !is_mail(name) => Ok(Original::Text(text, hash)),
        Ok(text) => Ok(Original::Binary(text.into_bytes(), hash)),
        Err(e) => Ok(Original::Binary(e.into_bytes(), hash)),
    }
}

/// Hand each text original to `visit` as ("shelf:<path>", text), one at a time.
pub fn each(shelf: &Shelf, visit: &mut dyn FnMut(String, String) -> Result<()>) -> Result<()> {
    let mut skipped = Skipped::default();
    for (prefix, root) in shelf.folders() {
        walk(&directory(root)?, &prefix, visit, &mut skipped)?;
    }
    skipped.report();
    Ok(())
}

/// Names a walk leaves out: hidden ones, and the lock file an office program keeps beside a document someone has open
/// (`~$name`), which holds that person's name and no text.
fn passed_over(name: &str) -> bool {
    name.starts_with('.') || name.starts_with("~$")
}

fn walk(
    dir: &sys::Handle,
    prefix: &str,
    visit: &mut dyn FnMut(String, String) -> Result<()>,
    skipped: &mut Skipped,
) -> Result<()> {
    for (name, known) in entries(dir)? {
        let name = name.as_str();
        if passed_over(name) {
            continue;
        }
        let rel = format!("{prefix}{}", compose_hangul(name));
        let kind = match known.or_else(|| stat(dir, name).map(|s| s.0)) {
            Some(kind) => kind,
            None => {
                skipped.add(name);
                continue;
            }
        };
        match kind {
            Kind::Directory => match subdir(dir, name.as_ref()) {
                Ok(sub) => walk(&sub, &format!("{rel}/"), visit, skipped)?,
                Err(_) => skipped.add(name),
            },
            Kind::File
                if matches!(
                    Path::new(name).extension().and_then(|e| e.to_str()),
                    Some("md" | "txt")
                ) =>
            {
                let Ok(mut file) = original(dir, name.as_ref()) else {
                    skipped.add(name);
                    continue;
                };
                let mut text = String::new();
                match file.read_to_string(&mut text) {
                    // A byte order mark from a Windows editor is not part of the text.
                    Ok(_) if !text.contains('\0') => {
                        let text = text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text);
                        visit(format!("shelf:{rel}"), text)?
                    }
                    Ok(_) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::InvalidData => (),
                    Err(_) => skipped.add(name),
                }
            }
            _ => (),
        }
    }
    Ok(())
}


/// Each regular file under the shelf whose extension is in `exts` (lower case, no dot), as
/// (path, size in bytes, modified time in seconds). Symlinks are not followed.
pub fn each_file(shelf: &Shelf, exts: &[String], visit: &mut dyn FnMut(String, u64, i64)) -> Result<()> {
    let mut skipped = Skipped::default();
    for (prefix, root) in shelf.folders() {
        walk_files(&directory(root)?, &prefix, exts, visit, &mut skipped)?;
    }
    skipped.report();
    Ok(())
}

fn walk_files(
    dir: &sys::Handle,
    prefix: &str,
    exts: &[String],
    visit: &mut dyn FnMut(String, u64, i64),
    skipped: &mut Skipped,
) -> Result<()> {
    for (name, _) in entries(dir)? {
        let name = name.as_str();
        if passed_over(name) {
            continue;
        }
        let rel = format!("{prefix}{}", compose_hangul(name));
        let Some((kind, size, modified)) = stat(dir, name) else {
            skipped.add(name);
            continue;
        };
        match kind {
            Kind::Directory => match subdir(dir, name.as_ref()) {
                Ok(sub) => walk_files(&sub, &format!("{rel}/"), exts, visit, skipped)?,
                Err(_) => skipped.add(name),
            },
            Kind::File => {
                let ext = Path::new(name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if exts.iter().any(|e| e == "*" || *e == ext) {
                    visit(rel, size, modified);
                }
            }
            _ => (),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_reader_that_does_not_answer_in_its_wait_is_stopped() {
        let started = std::time::Instant::now();
        let mut c = std::process::Command::new("sleep");
        c.arg("30");
        let e = super::run_reader(&mut c, Some(std::time::Duration::from_secs(1))).unwrap_err();
        assert!(e.starts_with("READ_TIMEOUT"), "{e}");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let mut ok = std::process::Command::new("sh");
        ok.args(["-c", "echo why >&2; exit 3"]);
        let (status, stderr) = super::run_reader(&mut ok, None).unwrap();
        assert_eq!(status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&stderr).trim(), "why");
    }
    use super::*;

    fn folder(root: &Path) -> Shelf {
        Shelf::Folder(root.to_path_buf())
    }

    #[test]
    fn a_mail_goes_to_the_reader_although_its_bytes_are_text() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["mail.eml", "MAIL.EML", "note.txt"] {
            std::fs::write(tmp.path().join(name), "Subject: =?UTF-8?B?7ZWc6riA?=\n\nhello").unwrap();
        }
        let is_text = |name| matches!(open_original(&folder(tmp.path()), name).unwrap(), Original::Text(..));
        assert!(!is_text("mail.eml") && !is_text("MAIL.EML"));
        assert!(is_text("note.txt"));
    }

    #[test]
    fn named_shelves_are_seen_under_their_names_and_read_by_them() {
        let tmp = tempfile::tempdir().unwrap();
        let (laws, notes) = (tmp.path().join("a/laws"), tmp.path().join("b/notes"));
        std::fs::create_dir_all(laws.join("gov")).unwrap();
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(laws.join("gov/rule.md"), "rule").unwrap();
        std::fs::write(notes.join("day.md"), "day").unwrap();
        let shelf = Shelf::Named(vec![("laws".into(), laws.clone()), ("notes".into(), notes)]);
        let mut keys = Vec::new();
        each(&shelf, &mut |k, _| {
            keys.push(k);
            Ok(())
        })
        .unwrap();
        keys.sort();
        assert_eq!(keys, ["shelf:laws/gov/rule.md", "shelf:notes/day.md"]);
        assert_eq!(read(&shelf, "laws/gov/rule.md").unwrap().0, "rule");
        assert!(read(&shelf, "other/day.md").is_err());
        assert!(read(&shelf, "laws/../notes/day.md").is_err());
        assert_ne!(shelf.text().unwrap(), folder(&laws).text().unwrap(), "a changed shelf rebuilds the index");
        assert_eq!(shelf.folder("laws/gov"), Some(laws.join("gov")));
    }

    #[test]
    fn a_binary_original_is_described_instead_of_refused() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("reports")).unwrap();
        std::fs::write(tmp.path().join("reports/notes.txt"), "plain words").unwrap();
        let pdf = b"%PDF-1.7\n\xff\xfe\x00binary";
        std::fs::write(tmp.path().join("reports/scan.pdf"), pdf).unwrap();

        match open_original(&folder(tmp.path()), "reports/notes.txt").unwrap() {
            Original::Text(text, _) => assert_eq!(text, "plain words"),
            Original::Binary(..) => panic!("text original read as binary"),
        }
        match open_original(&folder(tmp.path()), "reports/scan.pdf").unwrap() {
            Original::Binary(bytes, sha256) => {
                assert_eq!(bytes, pdf.to_vec());
                assert_eq!(sha256, format!("{:x}", Sha256::digest(pdf)));
            }
            Original::Text(..) => panic!("binary original read as text"),
        }
        assert!(read(&folder(tmp.path()), "reports/scan.pdf").is_err());
        assert!(open_original(&folder(tmp.path()), "../outside.pdf").is_err());
    }


    fn indexed(root: &Path) -> Vec<String> {
        let mut keys = Vec::new();
        each(&folder(root), &mut |k, _| {
            keys.push(k);
            Ok(())
        })
        .unwrap();
        keys.sort();
        keys
    }

    #[test]
    fn a_decomposed_korean_name_is_indexed_and_read_by_its_composed_name() {
        let tmp = tempfile::tempdir().unwrap();
        // "회의" as macOS stores it: jamo, not syllables.
        let decomposed = "\u{1112}\u{116C}\u{110B}\u{1174}";
        std::fs::create_dir(tmp.path().join(format!("{decomposed}록"))).unwrap();
        std::fs::write(tmp.path().join(format!("{decomposed}록/{decomposed}.md")), "minutes").unwrap();
        std::fs::write(tmp.path().join(format!("{decomposed}록/{decomposed}.pdf")), b"%PDF\xff").unwrap();

        assert_eq!(indexed(tmp.path()), ["shelf:회의록/회의.md"]);
        assert_eq!(read(&folder(tmp.path()), "회의록/회의.md").unwrap().0, "minutes");
        let mut files = Vec::new();
        each_file(&folder(tmp.path()), &["pdf".to_string()], &mut |p, _, _| files.push(p)).unwrap();
        assert_eq!(files, ["회의록/회의.pdf"]);
        assert!(matches!(open_original(&folder(tmp.path()), &files[0]).unwrap(), Original::Binary(..)));
    }

    #[test]
    fn compose_hangul_joins_jamo_and_leaves_other_text() {
        assert_eq!(compose_hangul("\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}"), "한글");
        assert_eq!(compose_hangul("회의 notes-1.md"), "회의 notes-1.md");
    }

    #[test]
    #[cfg(unix)]
    fn an_unreadable_original_is_skipped_instead_of_stopping_the_index() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("open.md"), "kept").unwrap();
        let locked = tmp.path().join("locked.md");
        std::fs::write(&locked, "hidden").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let shut = tmp.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::write(shut.join("in.md"), "inside").unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        if File::open(&locked).is_ok() {
            return; // Running as root: permissions cannot make the file unreadable.
        }
        let keys = indexed(tmp.path());
        let mut files = Vec::new();
        let walked = each_file(&folder(tmp.path()), &["md".to_string()], &mut |p, _, _| files.push(p));
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(keys, ["shelf:open.md"]);
        walked.unwrap();
        files.sort();
        assert_eq!(files, ["locked.md", "open.md"]);
    }

    #[test]
    fn a_page_range_is_small_and_well_formed() {
        assert_eq!(page_count("3-5"), Some(3));
        assert_eq!(page_count("1,3,7-8"), Some(4));
        assert_eq!(page_count("0-2"), None);
        assert_eq!(page_count("5-3"), None);
        assert_eq!(page_count("1;rm"), None);
        assert!(convert(b"%PDF", "a.pdf", "1-6").is_err());
        assert!(convert(b"%PDF", "a.pdf", "x").is_err());
    }
}

#[cfg(all(test, unix))]
mod reader_tests {
    use super::convert;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_reader_script_gives_the_pages_or_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("reader");
        std::fs::write(
            &script,
            "#!/bin/sh\nif [ \"$2\" = 7-7 ]; then exit 137; fi\nif [ \"$2\" = 9-9 ]; then echo '{\"code\":\"ZIP_BOMB\",\"error\":\"too large\"}' >&2; exit 2; fi\nprintf 'pages %s' \"$2\" > \"$3\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: no other test in this crate reads BENEDICT_READER.
        unsafe { std::env::set_var("BENEDICT_READER", &script) };
        let read = convert(b"deck", "deck.pptx", "1-2");
        let refused = convert(b"deck", "deck.pptx", "9-9");
        let killed = convert(b"deck", "deck.pptx", "7-7");
        unsafe { std::env::remove_var("BENEDICT_READER") };
        assert_eq!(read.unwrap().as_deref(), Some("pages 1-2"));
        let why = refused.unwrap_err();
        assert!(why.starts_with("kordoc could not read this original: "), "{why}");
        assert!(why.contains("ZIP_BOMB"), "{why}");
        let why = killed.unwrap_err();
        assert!(why.contains("the reader ended with"), "{why}");
    }
}
