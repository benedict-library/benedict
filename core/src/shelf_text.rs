//! Text of the shelf originals that are not text: PDF, HWP, office documents, slides and archives.
//! The librarian reads them with the readers each cycle, newest first and within a time budget, and
//! keeps the text in the database. The index then holds each as a `shelf:<path>` document like a
//! text original, and vectors are made from it, so a search finds what is inside these originals.
//! `LIBRARY_SHELF_READ` names the extensions to read (none by default);
//! `LIBRARY_SHELF_PRIVATE` is a pattern of paths kept by name only (personal papers).
use crate::index_store::{WRITE_WAIT, has_table, sql_error};
use crate::records::{Database, backend, project, sqlite};
use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use rusqlite::params;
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
/// Seconds per page before there are records: eight files inside archives on the shelf, five pages
/// each at most, took 7.6 s on average to read.
const READ_SEED: f64 = 1.5;
/// The readers read the first five pages of a file inside an archive (BENEDICT_ARCHIVE_PAGES).
const ARCHIVE_FILE_PAGES: usize = 5;
const PACE_RECORDS: i64 = 50;

/// The reading records of a library: seconds per page of recent reads. A read that was stopped is
/// recorded at the wait it had, a lower bound of its time, so the next wait is longer.
struct Pace<'a> {
    db: &'a rusqlite::Connection,
    project: &'a str,
    key: &'a str,
    records: Vec<(f64, bool)>,
    cuts: usize,
}

impl<'a> Pace<'a> {
    fn load(db: &'a rusqlite::Connection, project: &'a str, key: &'a str) -> Result<Self> {
        let mut stmt = db
            .prepare("SELECT seconds_per_page, cut FROM benedict_read_pace WHERE project=?1 AND library=?2 ORDER BY seq")
            .map_err(sql_error)?;
        let records = stmt
            .query_map(params![project, key], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)))
            .map_err(sql_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql_error)?;
        Ok(Pace { db, project, key, records, cuts: 0 })
    }

    fn wait(&self, pages: usize) -> Duration {
        crate::vectors::wait_for_pace(pages, &self.records, READ_SEED)
    }

    fn record(&mut self, pace: f64, cut: bool) -> Result<()> {
        let at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
        self.db
            .execute(
                "INSERT INTO benedict_read_pace (project, library, seq, at, seconds_per_page, cut) VALUES (?1,?2,
                (SELECT COALESCE(MAX(seq), 0) + 1 FROM benedict_read_pace WHERE project=?1 AND library=?2),?3,?4,?5)",
                params![self.project, self.key, at, pace, cut],
            )
            .map_err(sql_error)?;
        self.db
            .execute(
                "DELETE FROM benedict_read_pace WHERE project=?1 AND library=?2 AND seq NOT IN
                (SELECT seq FROM benedict_read_pace WHERE project=?1 AND library=?2 ORDER BY seq DESC LIMIT ?3)",
                params![self.project, self.key, PACE_RECORDS],
            )
            .map_err(sql_error)?;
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

fn extensions() -> Vec<String> {
    std::env::var("LIBRARY_SHELF_READ")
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
fn read_original(root: &Path, name: &str, pages: usize, pace: &mut Pace) -> Result<String> {
    let bytes = match crate::shelf::open_original(root, name)? {
        crate::shelf::Original::Binary(bytes, _) => bytes,
        crate::shelf::Original::Text(text, _) => return Ok(text),
    };
    let archive = name.to_ascii_lowercase().ends_with(".zip");
    let mut out = String::new();
    for (i, range) in groups(name, pages).iter().enumerate() {
        let units = crate::shelf::page_count(range).unwrap_or(1) * if archive { ARCHIVE_FILE_PAGES } else { 1 };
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

/// The librarian step: read the originals that are new or changed since the last cycle.
pub fn refresh(config: &Path, key: &str) -> Value {
    match run(config, key) {
        Ok(step) => step,
        Err(e) => json!({"status":"failed","error":e}),
    }
}

fn run(config: &Path, key: &str) -> Result<Value> {
    let exts = extensions();
    if exts.is_empty() {
        return Ok(json!({"status":"not_configured"}));
    }
    let reg = crate::local::Registry::open(config)?;
    let Some(root) = reg.shelf_root(key)? else {
        return Ok(json!({"status":"not_configured","reason":"the library has no shelf"}));
    };
    let Database::Sqlite(path) = backend()? else {
        return Ok(json!({"status":"not_configured","reason":"the shelf text uses the SQLite database"}));
    };
    let private = match std::env::var("LIBRARY_SHELF_PRIVATE") {
        Ok(p) if !p.trim().is_empty() => Some(Regex::new(&p).map_err(|e| format!("LIBRARY_SHELF_PRIVATE: {e}"))?),
        _ => None,
    };
    let started = Instant::now();
    let budget = Duration::from_secs(number("LIBRARY_SHELF_READ_SECONDS", 900));
    let pages = number("LIBRARY_SHELF_READ_PAGES", 20).max(1) as usize;
    let project = project()?;
    let db = sqlite(&path, true)?;
    db.busy_timeout(WRITE_WAIT).map_err(sql_error)?;
    db.execute_batch(SCHEMA).map_err(sql_error)?;
    let mut files = Vec::new();
    crate::shelf::each_file(&root, &exts, &mut |p, size, mtime| files.push((p, size as i64, mtime)))?;
    let have: HashMap<String, (i64, i64, String, String)> = {
        let mut stmt = db
            .prepare("SELECT path, size, mtime, status, read_at FROM benedict_shelf_text WHERE project=?1 AND library=?2")
            .map_err(sql_error)?;
        stmt.query_map(params![project, key], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))))
            .map_err(sql_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql_error)?
    };
    let seen: HashSet<&str> = files.iter().map(|(p, _, _)| p.as_str()).collect();
    let gone: Vec<&String> = have.keys().filter(|p| !seen.contains(p.as_str())).collect();
    for p in &gone {
        db.execute(
            "DELETE FROM benedict_shelf_text WHERE project=?1 AND library=?2 AND path=?3",
            params![project, key, p],
        )
        .map_err(sql_error)?;
    }
    let now = Utc::now();
    let due = |status: &str, read_at: &str| {
        status.starts_with("failed")
            && DateTime::parse_from_rfc3339(read_at)
                .map_or(true, |t| now.signed_duration_since(t).to_std().unwrap_or_default() >= RETRY)
    };
    let mut todo: Vec<&(String, i64, i64)> = files
        .iter()
        .filter(|(p, size, mtime)| match have.get(p) {
            Some((s, m, status, read_at)) => (s, m) != (size, mtime) || due(status, read_at),
            None => true,
        })
        .collect();
    todo.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    let (mut read, mut kept_private, mut failed, mut done) = (0usize, 0usize, 0usize, 0usize);
    let mut pace = Pace::load(&db, &project, key)?;
    for (p, size, mtime) in &todo {
        if started.elapsed() >= budget {
            break;
        }
        let (status, text) = if private.as_ref().is_some_and(|r| r.is_match(p)) {
            kept_private += 1;
            ("private".to_string(), String::new())
        } else {
            match read_original(&root, p, pages, &mut pace) {
                Ok(text) => {
                    read += 1;
                    ("read".to_string(), text)
                }
                Err(e) => {
                    failed += 1;
                    (format!("failed: {}", e.chars().take(200).collect::<String>()), String::new())
                }
            }
        };
        db.execute(
            "INSERT INTO benedict_shelf_text (project, library, path, size, mtime, status, text, read_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT (project, library, path) DO UPDATE SET
             size=excluded.size, mtime=excluded.mtime, status=excluded.status, text=excluded.text, read_at=excluded.read_at",
            params![project, key, p, size, mtime, status, text, Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)],
        )
        .map_err(sql_error)?;
        done += 1;
    }
    let left = todo.len() - done;
    Ok(json!({"status": if left > 0 { "partial" } else { "ok" }, "originals": files.len(), "read": read,
        "private": kept_private, "failed": failed, "left": left, "removed": gone.len(),
        "seconds": (started.elapsed().as_secs_f64() * 10.0).round() / 10.0}))
}

fn open() -> Option<(rusqlite::Connection, String)> {
    let Ok(Database::Sqlite(path)) = backend() else { return None };
    let db = sqlite(&path, false).ok()?;
    db.busy_timeout(WRITE_WAIT).ok()?;
    if !has_table(&db, "benedict_shelf_text").ok()? {
        return None;
    }
    Some((db, project().ok()?))
}

/// Hand each read original to `visit` as ("shelf:<path>", document). A failed reading is left out
/// until it succeeds; an original kept by name only is indexed by its name.
pub(crate) fn each(key: &str, visit: &mut dyn FnMut(String, String) -> Result<()>) -> Result<()> {
    let Some((db, project)) = open() else { return Ok(()) };
    let rows: Vec<(String, String)> = {
        let mut stmt = db
            .prepare(
                "SELECT path, text FROM benedict_shelf_text WHERE project=?1 AND library=?2
                 AND status IN ('read','private') ORDER BY path",
            )
            .map_err(sql_error)?;
        stmt.query_map(params![project, key], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(sql_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql_error)?
    };
    drop(db);
    for (path, text) in rows {
        visit(format!("shelf:{path}"), document(&path, &text))?;
    }
    Ok(())
}

/// The indexed text of a shelf original: a text original as it is, another as the librarian read it.
pub(crate) fn text(root: &Path, key: &str, name: &str) -> Result<String> {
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
    let (db, project) = open()?;
    db.query_row(
        "SELECT text FROM benedict_shelf_text WHERE project=?1 AND library=?2 AND path=?3
         AND status IN ('read','private')",
        params![project, key, name],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .map(|t| document(name, &t))
}

fn text_with(root: &Path, name: &str, stored: impl FnOnce() -> Option<String>) -> Result<String> {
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
        assert_eq!(super::text_with(&dir, "big.zip", || Some("kept".to_string())).unwrap(), "kept");
    }

    #[test]
    fn without_a_stored_text_the_original_is_read() {
        let dir = std::env::temp_dir().join(format!("benedict-unstored-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("note.md"), "# note\n").unwrap();
        assert_eq!(super::text_with(&dir, "note.md", || None).unwrap(), "# note\n");
        assert!(super::text_with(&dir, "missing.md", || None).is_err());
    }

    #[test]
    fn a_stopped_read_is_recorded_as_a_lower_bound_so_the_next_wait_is_longer() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(super::SCHEMA).unwrap();
        let mut pace = super::Pace::load(&db, "p", "k").unwrap();
        for _ in 0..10 {
            pace.record(1.0, false).unwrap();
        }
        let before = pace.wait(5);
        pace.record(before.as_secs_f64() / 5.0, true).unwrap();
        assert!(pace.wait(5) > before);
        assert_eq!(super::Pace::load(&db, "p", "k").unwrap().records.len(), 11);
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
