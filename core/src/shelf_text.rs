//! Text of the shelf originals that are not text: PDF, HWP, office documents, slides and archives.
//! The librarian reads them with the readers each cycle, newest first and within a time budget, and
//! keeps the text in the database. The index then holds each as a `shelf:<path>` document like a
//! text original, and vectors are made from it, so a search finds what is inside these originals.
//! `LIBRARY_SHELF_READ` names the extensions to read (none by default);
//! `LIBRARY_SHELF_PRIVATE` is a pattern of paths kept by name only (personal papers), and `LIBRARY_SHELF_PRIVATE_EXCEPT` one
//! of file names that are read all the same. `LIBRARY_SHELF_CLOSED` is a pattern of paths no reader opens for an agent
//! (identity papers): `read --pages` gives their name too.
//! Originals without text to read are kept by their name, folders, size and time: `LIBRARY_SHELF_PICTURES` names the
//! extensions of pictures, whose vector is also made from what they show (`vectors`), and `LIBRARY_SHELF_NAMES` those of
//! other media (video, audio, mail, fonts, design files).
use crate::index_store::{SCOPE, has_table, sql_error};
use crate::records::{Database, backend, project, sqlite};
use crate::vectors::{Place, Store};
use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS benedict_shelf_text (project TEXT NOT NULL, library TEXT NOT NULL,
    path TEXT NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL, status TEXT NOT NULL, text TEXT NOT NULL,
    read_at TEXT NOT NULL, PRIMARY KEY (project, library, path)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS benedict_read_pace (project TEXT NOT NULL, library TEXT NOT NULL, seq INTEGER NOT NULL,
    at TEXT NOT NULL, seconds_per_page REAL NOT NULL, cut INTEGER NOT NULL, PRIMARY KEY (project, library, seq)) WITHOUT ROWID;";
/// The same tables in PostgreSQL. They are made with the index tables, so every connection finds them.
pub(crate) const POSTGRES_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS benedict_shelf_text (project TEXT NOT NULL, library TEXT NOT NULL,
    path TEXT NOT NULL, size BIGINT NOT NULL, mtime BIGINT NOT NULL, status TEXT NOT NULL, text TEXT NOT NULL,
    read_at TEXT NOT NULL, PRIMARY KEY (project, library, path));
    CREATE TABLE IF NOT EXISTS benedict_read_pace (project TEXT NOT NULL, library TEXT NOT NULL, seq BIGINT NOT NULL,
    at TEXT NOT NULL, seconds_per_page DOUBLE PRECISION NOT NULL, cut INTEGER NOT NULL, PRIMARY KEY (project, library, seq));";
/// Seconds per page before there are records: eight files inside archives on the shelf, five pages
/// each at most, took 7.6 s on average to read.
const READ_SEED: f64 = 1.5;
/// The readers read the first five pages of a file inside an archive (BENEDICT_ARCHIVE_PAGES).
const ARCHIVE_FILE_PAGES: usize = 5;
const PACE_RECORDS: i64 = 50;

/// The reading records of a library: seconds per page of recent reads. A read that was stopped is
/// recorded at the wait it had, a lower bound of its time, so the next wait is longer.
struct Pace<'a> {
    store: Store<'a>,
    records: Vec<(f64, bool)>,
    cuts: usize,
}

impl<'a> Pace<'a> {
    fn load(store: Store<'a>) -> Result<Self> {
        let records = store
            .list_with(&["seconds_per_page", "cut"], "benedict_read_pace", "ORDER BY seq", &[])?
            .into_iter()
            .map(|row| Ok((row[0].parse().map_err(|_| "invalid pace record".to_string())?, row[1] != "0")))
            .collect::<Result<_>>()?;
        Ok(Pace { store, records, cuts: 0 })
    }

    fn wait(&self, pages: usize) -> Duration {
        crate::vectors::wait_for_pace(pages, &self.records, READ_SEED)
    }

    fn record(&mut self, pace: f64, cut: bool) -> Result<()> {
        let at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
        let add = format!(
            "INSERT INTO benedict_read_pace (project, library, seq, at, seconds_per_page, cut)
            SELECT :'project', :'library', COALESCE(MAX(seq), 0) + 1, :'at', CAST(:'pace' AS DOUBLE PRECISION),
            CAST(:'cut' AS INTEGER) FROM benedict_read_pace WHERE {SCOPE}"
        );
        let old = format!(
            "DELETE FROM benedict_read_pace WHERE {SCOPE} AND seq NOT IN
            (SELECT seq FROM benedict_read_pace WHERE {SCOPE} ORDER BY seq DESC LIMIT {PACE_RECORDS})"
        );
        self.store.change(&[&add, &old], &[("at", &at), ("pace", &pace.to_string()), ("cut", if cut { "1" } else { "0" })])?;
        self.records.push((pace, cut));
        if self.records.len() > PACE_RECORDS as usize {
            self.records.remove(0);
        }
        if cut {
            self.cuts += 1;
        }
        Ok(())
    }
}
/// Characters kept per original: enough for a search to find it; the whole is read with --pages.
const MAX_CHARS: usize = 60_000;
/// A reading that failed is tried again after this long, or as soon as the original changes.
const RETRY: Duration = Duration::from_secs(7 * 86_400);
/// The rows the index holds: every one but a reading that failed.
const INDEXED: &str = "status IN ('read','private','picture','name')";

/// What the librarian does with an original, by its extension. An extension in two lists is taken as the first of them.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Read,
    Picture,
    Name,
}

impl Way {
    /// Whether a row was kept this way; if not (the operator moved the extension to another list), it is taken again.
    fn kept(self, status: &str) -> bool {
        match self {
            Way::Read => !matches!(status, "picture" | "name"),
            Way::Picture => matches!(status, "picture" | "private"),
            Way::Name => matches!(status, "name" | "private"),
        }
    }
}

/// What is known of an original without opening it. With its size and time in the text, another file under the same name
/// is a changed document, and its vector is made again.
fn known(path: &str, way: Way, size: i64, mtime: i64) -> String {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let kind = if way == Way::Picture { format!("picture ({ext})") } else { ext };
    let size = if size >= 100_000 { format!("{:.1} MB", size as f64 / 1e6) } else { format!("{size} bytes") };
    let at = DateTime::from_timestamp(mtime, 0).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string());
    [Some(kind), Some(size), at].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
}

fn extensions(setting: &str) -> Vec<String> {
    std::env::var(setting)
        .unwrap_or_default()
        .split(',')
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect()
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

/// The page ranges read from one original: an archive one file at a time (in an archive a page is a
/// file, and several files at once take more memory than a small library container has), others five pages.
pub(crate) fn groups(name: &str, pages: usize) -> Vec<String> {
    let step = if name.to_ascii_lowercase().ends_with(".zip") { 1 } else { crate::shelf::MAX_PAGES };
    (1..=pages)
        .step_by(step)
        .map(|a| format!("{a}-{}", (a + step - 1).min(pages)))
        .collect()
}

/// The indexed document of a read original: its file name as the title, its path (folder names say
/// what a file is about as much as its name), then its text.
pub(crate) fn document(path: &str, text: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    format!("# {name}\n\n{path}\n\n{text}")
}

/// One reading, and one more with the longer wait when the first was stopped (the rule of the embedding
/// step): a slow original is waited on long enough, and one that never answers is left to a later cycle.
fn read_part(bytes: &[u8], name: &str, range: &str, units: usize, pace: &mut Pace) -> Result<Result<Option<String>>> {
    let mut last = String::new();
    for _ in 0..2 {
        let wait = pace.wait(units);
        let began = Instant::now();
        match crate::shelf::convert_within(bytes, name, range, Some(wait)) {
            Ok(part) => {
                pace.record(began.elapsed().as_secs_f64() / units as f64, false)?;
                return Ok(Ok(part));
            }
            Err(e) if e.starts_with("READ_TIMEOUT") => {
                pace.record(wait.as_secs_f64() / units as f64, true)?;
                last = e;
            }
            Err(e) => return Ok(Err(e)),
        }
    }
    Ok(Err(last))
}

/// Read the first pages of one original with the readers.
fn read_original(root: &crate::shelf::Shelf, name: &str, pages: usize, pace: &mut Pace) -> Result<String> {
    let bytes = match crate::shelf::open_original(root, name)? {
        crate::shelf::Original::Binary(bytes, _) => bytes,
        crate::shelf::Original::Text(text, _) => return Ok(text),
    };
    let archive = name.to_ascii_lowercase().ends_with(".zip");
    // Each page of an archive, and of a mail after the first, is a whole file.
    let holds_files = archive || crate::shelf::is_mail(name);
    let mut out = String::new();
    for (i, range) in groups(name, pages).iter().enumerate() {
        let units = crate::shelf::page_count(range).unwrap_or(1) * if holds_files { ARCHIVE_FILE_PAGES } else { 1 };
        let part = match read_part(&bytes, name, range, units, pace)? {
            Ok(Some(part)) => part,
            Ok(None) => return Err("no reader: set BENEDICT_READER or BENEDICT_KORDOC".into()),
            Err(e) if i == 0 => return Err(e),
            Err(_) => break,
        };
        // Past the last file of an archive, or the last page of a document, nothing comes back.
        if part.trim().is_empty() || (archive && !part.contains("## File ")) {
            break;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&part);
        if (!archive && part.chars().count() < 200) || out.chars().count() >= MAX_CHARS {
            break;
        }
    }
    Ok(out.chars().take(MAX_CHARS).collect())
}

/// The extensions the operator named, each with how its originals are kept.
fn ways() -> Vec<(String, Way)> {
    [
        ("LIBRARY_SHELF_READ", Way::Read),
        ("LIBRARY_SHELF_PICTURES", Way::Picture),
        ("LIBRARY_SHELF_NAMES", Way::Name),
    ]
    .into_iter()
    .flat_map(|(setting, way)| extensions(setting).into_iter().map(move |e| (e, way)))
    .collect()
}

/// How an original is kept; None when no setting names its extension.
fn way_of(ways: &[(String, Way)], path: &str) -> Option<Way> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    ways.iter().find(|(e, _)| *e == ext || e == "*").map(|(_, way)| *way)
}

/// The originals kept by name only: those whose path `LIBRARY_SHELF_PRIVATE` matches (personal papers), but for those
/// whose own file name `LIBRARY_SHELF_PRIVATE_EXCEPT` matches (a contract filed among them); and those whose path
/// `LIBRARY_SHELF_CLOSED` matches (identity papers), which `read --pages` does not open either.
pub(crate) struct Private {
    pattern: Option<Regex>,
    except: Option<Regex>,
    closed: Option<Regex>,
}

impl Private {
    pub(crate) fn pattern(&self) -> String {
        [&self.pattern, &self.closed].into_iter().flatten().map(Regex::as_str).collect::<Vec<_>>().join("|")
    }

    pub(crate) fn hides(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        self.closes(path)
            || self.pattern.as_ref().is_some_and(|p| p.is_match(path)) && !self.except.as_ref().is_some_and(|e| e.is_match(name))
    }

    /// Whether no reader opens the original for an agent.
    pub(crate) fn closes(&self, path: &str) -> bool {
        self.closed.as_ref().is_some_and(|c| c.is_match(path))
    }
}

pub(crate) fn private() -> Result<Option<Private>> {
    private_by(&|setting| Ok(std::env::var(setting).ok()))
}

/// The same before originals leave the library: a shell that did not read the library's settings file has no such
/// variable, so the file is looked at too.
pub(crate) fn private_of(config: &std::path::Path) -> Result<Option<Private>> {
    let file = config.with_file_name("settings.env");
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    private_by(&|setting| match std::env::var(setting) {
        Ok(p) if !p.trim().is_empty() => Ok(Some(p)),
        _ => in_settings(&text, setting).map_err(|e| format!("{}: {e}", file.display())),
    })
}

/// The value a settings file gives a name, last line first. On Linux and macOS a shell reads that file, so a value the
/// shell would change is refused, not guessed at; on Windows a line is a value as it stands.
fn in_settings(text: &str, setting: &str) -> Result<Option<String>> {
    let value = text.lines().rev().find_map(|line| {
        let line = line.trim();
        line.strip_prefix("export ").unwrap_or(line).trim_start().strip_prefix(setting)?.strip_prefix('=')
    });
    let Some(value) = value else { return Ok(None) };
    let inside = |quote: char| value.strip_prefix(quote).and_then(|v| v.strip_suffix(quote)).filter(|v| !v.contains(quote));
    if let Some(value) = inside('\'') {
        return Ok(Some(value.to_owned()));
    }
    let (value, changed) = match inside('"') {
        Some(value) => (value, value.contains(['\\', '$', '`'])),
        None => (value, value.contains(|c: char| c.is_whitespace() || "\\$`'\"|&;()<>*?[#~".contains(c))),
    };
    if changed && !cfg!(windows) {
        return Err(format!("write the value of {setting} in single quotes, so that it is known what stays"));
    }
    Ok(Some(value.to_owned()))
}

fn private_by(setting: &dyn Fn(&str) -> Result<Option<String>>) -> Result<Option<Private>> {
    let read = |name: &str| match setting(name)? {
        Some(p) if !p.trim().is_empty() => Regex::new(&p).map(Some).map_err(|e| format!("{name}: {e}")),
        _ => Ok(None),
    };
    let (pattern, closed) = (read("LIBRARY_SHELF_PRIVATE")?, read("LIBRARY_SHELF_CLOSED")?);
    let except = read("LIBRARY_SHELF_PRIVATE_EXCEPT")?;
    Ok((pattern.is_some() || closed.is_some()).then_some(Private { pattern, except, closed }))
}

/// Read one original the way its extension says and keep what was read. Gives the status it is kept with.
#[allow(clippy::too_many_arguments)]
fn take(
    pace: &mut Pace,
    root: &crate::shelf::Shelf,
    private: Option<&Private>,
    way: Way,
    pages: usize,
    p: &str,
    size: i64,
    mtime: i64,
) -> Result<String> {
    let (status, text) = if private.is_some_and(|r| r.hides(p)) {
        ("private".to_string(), String::new())
    } else if way == Way::Picture {
        ("picture".to_string(), known(p, Way::Picture, size, mtime))
    } else if way == Way::Name {
        ("name".to_string(), known(p, Way::Name, size, mtime))
    } else {
        match read_original(root, p, pages, pace) {
            Ok(text) => ("read".to_string(), text),
            Err(e) => (format!("failed: {}", e.chars().take(200).collect::<String>()), String::new()),
        }
    };
    let (size, mtime, at) = (size.to_string(), mtime.to_string(), Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true));
    pace.store.change(
        &["INSERT INTO benedict_shelf_text (project, library, path, size, mtime, status, text, read_at)
          VALUES (:'project', :'library', :'path', CAST(:'size' AS BIGINT), CAST(:'mtime' AS BIGINT), :'status', :'body', :'at')
          ON CONFLICT (project, library, path) DO UPDATE SET
          size=excluded.size, mtime=excluded.mtime, status=excluded.status, text=excluded.text, read_at=excluded.read_at"],
        &[("path", p), ("size", &size), ("mtime", &mtime), ("status", &status), ("body", &text), ("at", &at)],
    )?;
    Ok(status)
}

/// Read one original now, without a walk over the shelf: the one an agent just wrote. The row is the one the next cycle
/// would keep, so that cycle finds it read. Gives the path in the library's spelling and the status.
pub(crate) fn read_one(shelf: &crate::shelf::Shelf, key: &str, name: &str) -> Result<(String, String)> {
    let name = crate::shelf::compose_hangul(name);
    let way = way_of(&ways(), &name)
        .ok_or("no setting names this extension: LIBRARY_SHELF_READ, LIBRARY_SHELF_PICTURES or LIBRARY_SHELF_NAMES")?;
    let (size, mtime) = crate::shelf::size_and_time(shelf, &name)?;
    let project = project()?;
    let mut pace = Pace::load(open(&project, key, true)?.ok_or("the shelf text database cannot be opened")?)?;
    let pages = number("LIBRARY_SHELF_READ_PAGES", 20).max(1) as usize;
    let status = take(&mut pace, shelf, private()?.as_ref(), way, pages, &name, size as i64, mtime)?;
    if status.starts_with("failed") { Err(status) } else { Ok((name, status)) }
}

/// Forget the text of one original that is no longer on the shelf.
pub(crate) fn forget_one(key: &str, name: &str) -> Result<()> {
    let project = project()?;
    let mut store = open(&project, key, true)?.ok_or("the shelf text database cannot be opened")?;
    store.change(&[&format!("DELETE FROM benedict_shelf_text WHERE {SCOPE} AND path=:'path'")], &[("path", name)]).map(|_| ())
}

/// How many originals have no text, by the reason the reader gave: its code (`ZIP_BOMB`, `ENCRYPTED`), or the first words.
fn reasons<'a>(failures: impl Iterator<Item = &'a str>) -> std::collections::BTreeMap<String, usize> {
    let mut out = std::collections::BTreeMap::new();
    for status in failures {
        let why = status.trim_start_matches("failed: ");
        let code = why.split_once("\"code\":\"").and_then(|(_, rest)| rest.split_once('"')).map(|(code, _)| code);
        let why = code.unwrap_or_else(|| why.split(':').next().unwrap_or(why));
        *out.entry(why.to_string()).or_insert(0) += 1;
    }
    out
}

/// The librarian step: read the originals that are new or changed since the last cycle.
pub fn refresh(config: &Path, key: &str) -> Value {
    match run(config, key) {
        Ok(step) => step,
        Err(e) => json!({"status":"failed","error":e}),
    }
}

fn run(config: &Path, key: &str) -> Result<Value> {
    let ways = ways();
    let exts: Vec<String> = ways.iter().map(|(e, _)| e.clone()).collect();
    let way = |path: &str| way_of(&ways, path).unwrap_or(Way::Read);
    if exts.is_empty() {
        return Ok(json!({"status":"not_configured"}));
    }
    let reg = crate::local::Registry::open(config)?;
    let Some(root) = reg.shelf(key)? else {
        return Ok(json!({"status":"not_configured","reason":"the library has no shelf"}));
    };
    let private = private()?;
    let started = Instant::now();
    let budget = Duration::from_secs(number("LIBRARY_SHELF_READ_SECONDS", 900));
    let pages = number("LIBRARY_SHELF_READ_PAGES", 20).max(1) as usize;
    let project = project()?;
    let mut pace = Pace::load(open(&project, key, true)?.ok_or("the shelf text database cannot be opened")?)?;
    let mut files = Vec::new();
    crate::shelf::each_file(&root, &exts, &mut |p, size, mtime| files.push((p, size as i64, mtime)))?;
    let have: HashMap<String, (i64, i64, String, String)> = pace
        .store
        .list_with(&["path", "size", "mtime", "status", "read_at"], "benedict_shelf_text", "", &[])?
        .into_iter()
        .filter_map(|row| {
            let [p, size, mtime, status, read_at] = <[String; 5]>::try_from(row).ok()?;
            Some((p, (size.parse().ok()?, mtime.parse().ok()?, status, read_at)))
        })
        .collect();
    let seen: HashSet<&str> = files.iter().map(|(p, _, _)| p.as_str()).collect();
    let gone: Vec<&String> = have.keys().filter(|p| !seen.contains(p.as_str())).collect();
    if !gone.is_empty() {
        let names: Vec<String> = (0..gone.len()).map(|i| format!("gone{i}")).collect();
        let deletes: Vec<String> =
            names.iter().map(|n| format!("DELETE FROM benedict_shelf_text WHERE {SCOPE} AND path=:'{n}'")).collect();
        let values: Vec<(&str, &str)> = names.iter().zip(&gone).map(|(n, p)| (n.as_str(), p.as_str())).collect();
        pace.store.change(&deletes.iter().map(String::as_str).collect::<Vec<_>>(), &values)?;
    }
    let now = Utc::now();
    let due = |status: &str, read_at: &str| {
        status.starts_with("failed")
            && DateTime::parse_from_rfc3339(read_at)
                .map_or(true, |t| now.signed_duration_since(t).to_std().unwrap_or_default() >= RETRY)
    };
    // The pattern may have changed since an original was taken: one it no longer covers is read, and one it covers now
    // is kept by name only.
    let hidden = |p: &str| private.as_ref().is_some_and(|r| r.hides(p));
    let mut todo: Vec<&(String, i64, i64)> = files
        .iter()
        .filter(|(p, size, mtime)| match have.get(p) {
            Some((s, m, status, read_at)) => (s, m) != (size, mtime) || due(status, read_at) || !way(p).kept(status) || (status == "private") != hidden(p),
            None => true,
        })
        .collect();
    todo.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    let (mut read, mut kept_private, mut failed, mut done) = (0usize, 0usize, 0usize, 0usize);
    let (mut pictures, mut names) = (0usize, 0usize);
    for (p, size, mtime) in &todo {
        if started.elapsed() >= budget {
            break;
        }
        let status = take(&mut pace, &root, private.as_ref(), way(p), pages, p, *size, *mtime)?;
        match status.as_str() {
            "private" => kept_private += 1,
            "picture" => pictures += 1,
            "name" => names += 1,
            "read" => read += 1,
            _ => failed += 1,
        }
        done += 1;
    }
    let left = todo.len() - done;
    let failures = pace.store.list_with(&["status"], "benedict_shelf_text", "AND status LIKE 'failed%'", &[])?;
    let unread = reasons(failures.iter().filter_map(|row| row.first()).map(String::as_str));
    Ok(json!({"status": if left > 0 { "partial" } else { "ok" }, "originals": files.len(), "read": read,
        "pictures": pictures, "names": names, "private": kept_private, "failed": failed, "unread": unread, "left": left, "removed": gone.len(),
        "seconds": (started.elapsed().as_secs_f64() * 10.0).round() / 10.0}))
}

/// The library's shelf text in its database: SQLite, or PostgreSQL through psql as the index and vectors are.
/// None when SQLite is read before the librarian made the table.
fn open<'a>(project: &'a str, key: &'a str, write: bool) -> Result<Option<Store<'a>>> {
    let database = match backend()? {
        Database::Sqlite(path) => {
            let db = sqlite(&path, write)?;
            if write {
                db.execute_batch(SCHEMA).map_err(sql_error)?;
            } else if !has_table(&db, "benedict_shelf_text")? {
                return Ok(None);
            }
            Place::Sqlite(db)
        }
        Database::Postgres(url) => Place::Postgres(url),
    };
    Ok(Some(Store { database, project, key }))
}

/// Hand each read original to `visit` as ("shelf:<path>", document). A failed reading is left out
/// until it succeeds; an original kept by name only is indexed by its name.
pub(crate) fn each(key: &str, visit: &mut dyn FnMut(String, String) -> Result<()>) -> Result<()> {
    let project = project()?;
    let Ok(Some(store)) = open(&project, key, false) else { return Ok(()) };
    let rows = store.list_with(&["path", "text"], "benedict_shelf_text", &format!("AND {INDEXED} ORDER BY path"), &[])?;
    drop(store);
    for [path, text] in rows.into_iter().filter_map(|row| <[String; 2]>::try_from(row).ok()) {
        visit(format!("shelf:{path}"), document(&path, &text))?;
    }
    Ok(())
}

/// The pictures of the shelf whose vector is made from what they show; those kept private are not among them.
pub(crate) fn pictures(key: &str) -> Result<HashSet<String>> {
    let project = project()?;
    let Some(store) = open(&project, key, false)? else { return Ok(HashSet::new()) };
    let rows = store.list_with(&["path"], "benedict_shelf_text", "AND status='picture'", &[])?;
    Ok(rows.into_iter().filter_map(|mut row| row.pop()).collect())
}

/// When each original that is not text was read, and its modified time in seconds. A file copied to the shelf keeps the
/// time it was made: of 87 originals one day brought, 33 were older than a week. The day it was read is the day it came.
pub(crate) fn times(key: &str) -> Result<HashMap<String, (String, i64)>> {
    let project = project()?;
    let Some(store) = open(&project, key, false)? else { return Ok(HashMap::new()) };
    let rows = store.list_with(&["path", "read_at", "mtime"], "benedict_shelf_text", "", &[])?;
    Ok(rows
        .into_iter()
        .filter_map(|row| <[String; 3]>::try_from(row).ok())
        .filter_map(|[path, read_at, mtime]| Some((path, (read_at, mtime.parse().ok()?))))
        .collect())
}

/// The indexed text of a shelf original: a text original as it is, another as the librarian read it.
pub(crate) fn text(root: &crate::shelf::Shelf, key: &str, name: &str) -> Result<String> {
    // A passage is those lines of its original.
    if let Some((original, first, last)) = crate::passage::parse(name) {
        return text(root, key, original).map(|full| crate::passage::text(original, &full, first, last));
    }
    text_with(root, name, || stored(key, name))
}

/// The text the librarian keeps for an original that is not text. It is what the index holds, so a search shows it
/// without reading the original: on a network shelf an archive of 824 MB was read whole for every search it came up
/// in, only to find it was not text (a search took 11 s instead of 0.9 s).
fn stored(key: &str, name: &str) -> Option<String> {
    let project = project().ok()?;
    let store = open(&project, key, false).ok()??;
    let rows = store
        .list_with(&["text"], "benedict_shelf_text", &format!("AND path=:'path' AND {INDEXED}"), &[("path", name)])
        .ok()?;
    rows.into_iter().next()?.into_iter().next().map(|t| document(name, &t))
}

/// The kept texts of several originals in one query, by path. Asked one by one, each took a database client of its own
/// (70 ms on PostgreSQL), and a search whose hits were all shelf originals spent over a second on them.
pub(crate) fn stored_many(key: &str, names: &[String]) -> HashMap<String, String> {
    let read = || -> Result<Vec<Vec<String>>> {
        let project = project()?;
        let Some(store) = open(&project, key, false)? else { return Ok(Vec::new()) };
        let ids: Vec<String> = (0..names.len()).map(|i| format!("path{i}")).collect();
        let values: Vec<(&str, &str)> = ids.iter().map(String::as_str).zip(names.iter().map(String::as_str)).collect();
        let list = ids.iter().map(|id| format!(":'{id}'")).collect::<Vec<_>>().join(",");
        store.list_with(&["path", "text"], "benedict_shelf_text", &format!("AND path IN ({list}) AND {INDEXED}"), &values)
    };
    if names.is_empty() {
        return HashMap::new();
    }
    read()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| <[String; 2]>::try_from(row).ok())
        .map(|[path, text]| { let text = document(&path, &text); (path, text) })
        .collect()
}

fn text_with(root: &crate::shelf::Shelf, name: &str, stored: impl FnOnce() -> Option<String>) -> Result<String> {
    match stored() {
        Some(text) => Ok(text),
        None => crate::shelf::read(root, name).map(|(text, _)| text),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_stored_text_is_used_without_reading_the_original() {
        // The original says something else: what comes back shows which was read.
        let dir = std::env::temp_dir().join(format!("benedict-stored-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("big.zip"), "read from the shelf").unwrap();
        assert_eq!(super::text_with(&crate::shelf::Shelf::Folder(dir.clone()), "big.zip", || Some("kept".to_string())).unwrap(), "kept");
    }

    #[test]
    fn without_a_stored_text_the_original_is_read() {
        let dir = std::env::temp_dir().join(format!("benedict-unstored-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("note.md"), "# note\n").unwrap();
        assert_eq!(super::text_with(&crate::shelf::Shelf::Folder(dir.clone()), "note.md", || None).unwrap(), "# note\n");
        assert!(super::text_with(&crate::shelf::Shelf::Folder(dir.clone()), "missing.md", || None).is_err());
    }

    #[test]
    fn a_stopped_read_is_recorded_as_a_lower_bound_so_the_next_wait_is_longer() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(super::SCHEMA).unwrap();
        let store = |db| super::Store { database: super::Place::Sqlite(db), project: "p", key: "k" };
        let mut pace = super::Pace::load(store(db)).unwrap();
        for _ in 0..10 {
            pace.record(1.0, false).unwrap();
        }
        let before = pace.wait(5);
        pace.record(before.as_secs_f64() / 5.0, true).unwrap();
        assert!(pace.wait(5) > before);
        let super::Place::Sqlite(db) = pace.store.database else { unreachable!() };
        assert_eq!(super::Pace::load(store(db)).unwrap().records.len(), 11);
    }
    use super::*;

    #[test]
    fn an_archive_is_read_a_file_at_a_time_and_a_document_five_pages_at_a_time() {
        assert_eq!(groups("a/b.ZIP", 3), ["1-1", "2-2", "3-3"]);
        assert_eq!(groups("a/b.pdf", 12), ["1-5", "6-10", "11-12"]);
        assert_eq!(groups("a/b.hwp", 5), ["1-5"]);
    }

    #[test]
    fn a_read_original_is_titled_by_its_file_name_and_holds_its_path() {
        assert_eq!(document("dir/제안서.hwp", "본문"), "# 제안서.hwp\n\ndir/제안서.hwp\n\n본문");
        assert_eq!(document("one.pdf", ""), "# one.pdf\n\none.pdf\n\n");
    }
}
