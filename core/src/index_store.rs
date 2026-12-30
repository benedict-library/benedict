//! The search index in the database. The librarian writes the catalog (each document's title,
//! summary and hash, not its text), the word counts and the lengths in one transaction; the
//! search room loads them into memory. SQLite and PostgreSQL hold the same four tables.
use crate::records::{Database, Fields, backend, pg_failure, pg_variables, project, psql, scope, sqlite};
use rusqlite::{Connection, params};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, Read, Seek, Write},
    process::Stdio,
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;

/// One version of a library's index. `shelf_root` is empty without a shelf.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct IndexState {
    pub root: String,
    pub shelf_root: String,
    pub indexed_at: String,
    pub documents: u64,
    /// When the library's vectors last changed; empty without vectors.
    pub vectors_at: String,
}

/// A document indexed again: its catalog row, length and word counts.
pub(crate) struct IndexedDoc {
    pub path: String,
    pub title: String,
    pub summary: String,
    pub hash: String,
    pub length: u64,
    pub terms: Vec<(String, u64)>,
}

pub(crate) enum IndexEntry {
    Document(IndexedDoc),
    Removed(String),
}

pub(crate) enum IndexRow {
    Catalog {
        path: String,
        title: String,
        summary: String,
        hash: String,
    },
    Length {
        path: String,
        length: u64,
    },
    Term {
        path: String,
        word: String,
        freq: u64,
    },
    /// One part of a document as a unit-length vector.
    Vector {
        path: String,
        vec: Vec<f32>,
    },
}

/// The vectors of document parts (32-bit floats, little-endian), the model they come from and how fast it answers.
pub(crate) fn vector_schema(sqlite: bool) -> String {
    let (bytes, real, rowid) = if sqlite { ("BLOB", "REAL", " WITHOUT ROWID") } else { ("BYTEA", "DOUBLE PRECISION", "") };
    format!(
        "CREATE TABLE IF NOT EXISTS benedict_vectors (project TEXT NOT NULL,
            library TEXT NOT NULL, path TEXT NOT NULL, part INTEGER NOT NULL, hash TEXT NOT NULL,
            vec {bytes} NOT NULL, PRIMARY KEY (project, library, path, part)){rowid};
        CREATE TABLE IF NOT EXISTS benedict_vector_identity (project TEXT NOT NULL, library TEXT NOT NULL,
            model TEXT NOT NULL, dim INTEGER NOT NULL, updated_at TEXT NOT NULL,
            PRIMARY KEY (project, library)){rowid};
        CREATE TABLE IF NOT EXISTS benedict_embed_pace (project TEXT NOT NULL, library TEXT NOT NULL,
            seq INTEGER NOT NULL, at TEXT NOT NULL, seconds_per_part {real} NOT NULL, cut INTEGER NOT NULL,
            PRIMARY KEY (project, library, seq)){rowid};"
    )
}

/// How long a PostgreSQL session waits for a lock. Waiting without end is no choice here: a session of this process may
/// hold the lock another session of it waits for, which PostgreSQL does not see as a deadlock (the search room once
/// stopped for good that way). What failed is done again at the next cycle. SQLite waits until the database is free
/// (`records::UNTIL_FREE`).
pub(crate) const WRITE_WAIT: Duration = Duration::from_secs(120);
const TABLES: [&str; 3] = ["benedict_terms", "benedict_lengths", "benedict_catalog"];
/// The same tables in PostgreSQL: one row of words for each document (see schema).
const POSTGRES_TABLES: [&str; 3] = ["benedict_words", "benedict_lengths", "benedict_catalog"];
pub(crate) const SCOPE: &str = "project=:'project' AND library=:'library'";

/// SQLite keeps a row for each word of each document. PostgreSQL keeps one row for each document, its words and their
/// counts side by side ("word 3 other 1"): the room reads the whole index when it changes, and a row for each word
/// made that ten times slower there than in SQLite (6.6 million words: 48 seconds against 5).
fn schema(sqlite: bool) -> String {
    let rowid = if sqlite { " WITHOUT ROWID" } else { "" };
    let words = if sqlite {
        "CREATE TABLE IF NOT EXISTS benedict_terms (project TEXT NOT NULL, library TEXT NOT NULL,
            word TEXT NOT NULL, path TEXT NOT NULL, freq BIGINT NOT NULL,
            PRIMARY KEY (project, library, path, word)) WITHOUT ROWID;"
    } else {
        // Releases up to 0.4.1 kept a row for each word here too.
        "CREATE TABLE IF NOT EXISTS benedict_words (project TEXT NOT NULL, library TEXT NOT NULL,
            path TEXT NOT NULL, words TEXT NOT NULL, PRIMARY KEY (project, library, path));
        DO $$ BEGIN IF to_regclass('benedict_terms') IS NOT NULL THEN
            INSERT INTO benedict_words SELECT project, library, path, string_agg(word || ' ' || freq, ' ')
                FROM benedict_terms GROUP BY project, library, path ON CONFLICT DO NOTHING;
            DROP TABLE benedict_terms;
        END IF; END $$;"
    };
    format!(
        "CREATE TABLE IF NOT EXISTS benedict_catalog (project TEXT NOT NULL, library TEXT NOT NULL,
            path TEXT NOT NULL, title TEXT NOT NULL, summary TEXT NOT NULL, hash TEXT NOT NULL,
            PRIMARY KEY (project, library, path)){rowid};
        {words}
        CREATE TABLE IF NOT EXISTS benedict_lengths (project TEXT NOT NULL, library TEXT NOT NULL,
            path TEXT NOT NULL, length BIGINT NOT NULL, PRIMARY KEY (project, library, path)){rowid};
        CREATE TABLE IF NOT EXISTS benedict_index_state (project TEXT NOT NULL, library TEXT NOT NULL,
            root TEXT NOT NULL, shelf_root TEXT NOT NULL, indexed_at TEXT NOT NULL,
            documents BIGINT NOT NULL, PRIMARY KEY (project, library)){rowid};"
    )
}

/// The index tables, made when they are missing. A session waits for a lock as long as SQLite does and then fails:
/// PostgreSQL by itself waits without end.
pub(crate) fn postgres_schema() -> String {
    format!(
        "SET lock_timeout = {};
        BEGIN;
        DO $$ BEGIN PERFORM pg_advisory_xact_lock(hashtext('benedict_index')); END $$;
        {}
        {}
        {}
        COMMIT;\n",
        WRITE_WAIT.as_millis(),
        schema(false),
        vector_schema(false),
        crate::shelf_text::POSTGRES_SCHEMA
    )
}

pub(crate) fn sql_error(e: rusqlite::Error) -> String {
    format!("index database: {e}")
}

fn io_error(e: std::io::Error) -> String {
    e.to_string()
}

/// A read connection to an SQLite database that holds an index, if any.
pub(crate) fn sqlite_index(path: &std::path::Path) -> Result<Option<Connection>> {
    if !path.exists() {
        return Ok(None);
    }
    let db = sqlite(path, false)?;
    let present: i64 = db
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='benedict_index_state'",
            [],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    Ok((present > 0).then_some(db))
}

pub(crate) fn has_table(db: &Connection, name: &str) -> Result<bool> {
    db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n > 0)
    .map_err(sql_error)
}

fn sqlite_state(db: &Connection, project: &str, library: &str) -> Result<Option<IndexState>> {
    use rusqlite::OptionalExtension as _;
    let state = db
        .query_row(
            "SELECT root, shelf_root, indexed_at, documents FROM benedict_index_state
            WHERE project=?1 AND library=?2",
            params![project, library],
            |r| {
                Ok(IndexState {
                    root: r.get(0)?,
                    shelf_root: r.get(1)?,
                    indexed_at: r.get(2)?,
                    documents: r.get::<_, i64>(3)? as u64,
                    vectors_at: String::new(),
                })
            },
        )
        .optional()
        .map_err(sql_error)?;
    let Some(mut state) = state else {
        return Ok(None);
    };
    if has_table(db, "benedict_vector_identity")? {
        state.vectors_at = db
            .query_row(
                "SELECT updated_at FROM benedict_vector_identity WHERE project=?1 AND library=?2",
                params![project, library],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql_error)?
            .unwrap_or_default();
    }
    Ok(Some(state))
}

/// The fields of one line of COPY text output.
fn copy_fields(line: &str) -> Vec<String> {
    line.split('\t')
        .map(|field| {
            if !field.contains('\\') {
                return field.to_owned();
            }
            let mut out = String::with_capacity(field.len());
            let mut chars = field.chars();
            while let Some(c) = chars.next() {
                if c != '\\' {
                    out.push(c);
                    continue;
                }
                match chars.next() {
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('b') => out.push('\u{8}'),
                    Some('f') => out.push('\u{c}'),
                    Some('v') => out.push('\u{b}'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            }
            out
        })
        .collect()
}

/// One line of COPY text input.
pub(crate) fn copy_line(out: &mut dyn Write, fields: &[&str]) -> std::io::Result<()> {
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            out.write_all(b"\t")?;
        }
        let bytes = field.as_bytes();
        let mut start = 0;
        for (j, byte) in bytes.iter().enumerate() {
            let escaped: &[u8] = match byte {
                b'\\' => b"\\\\",
                b'\t' => b"\\t",
                b'\n' => b"\\n",
                b'\r' => b"\\r",
                _ => continue,
            };
            out.write_all(&bytes[start..j])?;
            out.write_all(escaped)?;
            start = j + 1;
        }
        out.write_all(&bytes[start..])?;
    }
    out.write_all(b"\n")
}

pub(crate) fn psql_errors(status: std::process::ExitStatus, mut errors: std::fs::File) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    let mut stderr = Vec::new();
    errors.rewind().map_err(io_error)?;
    errors.read_to_end(&mut stderr).map_err(io_error)?;
    Err(pg_failure(status, &stderr))
}

/// Run `sql` (COPY ... TO STDOUT statements) and hand each output row to `row` as it arrives.
pub(crate) fn postgres_rows(
    url: &str,
    fields: &Fields<'_>,
    sql: &str,
    row: &mut dyn FnMut(Vec<String>) -> Result<()>,
) -> Result<()> {
    let errors = tempfile::tempfile().map_err(io_error)?;
    let mut child = psql(url)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(errors.try_clone().map_err(io_error)?)
        .spawn()
        .map_err(|e| format!("start PostgreSQL client: {e}"))?;
    let mut script = String::new();
    pg_variables(&mut script, fields);
    script.push_str("\\set VERBOSITY verbose\n");
    script.push_str(&postgres_schema());
    script.push_str(sql);
    let written = child
        .stdin
        .take()
        .ok_or("open psql stdin")?
        .write_all(script.as_bytes());
    let stdout = child.stdout.take().ok_or("open psql stdout")?;
    let mut handled = Ok(());
    for line in std::io::BufReader::new(stdout).split(b'\n') {
        let line = line.map_err(io_error).and_then(|bytes| {
            String::from_utf8(bytes).map_err(|_| "invalid UTF-8 from PostgreSQL".to_string())
        });
        if let Err(e) = line.and_then(|line| row(copy_fields(&line))) {
            let _ = child.kill();
            handled = Err(e);
            break;
        }
    }
    let status = child.wait().map_err(io_error)?;
    handled?;
    psql_errors(status, errors)?;
    written.map_err(io_error)
}

fn state_row(fields: &[String]) -> Result<IndexState> {
    match fields {
        [root, shelf_root, indexed_at, documents, vectors_at] => Ok(IndexState {
            vectors_at: vectors_at.clone(),
            root: root.clone(),
            shelf_root: shelf_root.clone(),
            indexed_at: indexed_at.clone(),
            documents: documents.parse().map_err(|_| "invalid index state")?,
        }),
        _ => Err("invalid index state".into()),
    }
}

/// When the vectors last changed, beside the index state; empty without vectors.
const VECTORS_AT: &str = "COALESCE((SELECT v.updated_at FROM benedict_vector_identity v
    WHERE v.project=:'project' AND v.library=:'library'), '')";

/// A vector from the hexadecimal digits of its bytes.
fn from_hex(digits: &str) -> Option<Vec<f32>> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut bytes = Vec::with_capacity(digits.len() / 2);
    for pair in digits.as_bytes().chunks(2) {
        bytes.push(digit(*pair.first()?)? << 4 | digit(*pair.get(1)?)?);
    }
    Some(crate::embed::from_bytes(&bytes))
}

/// The library's current index version; None before its first index.
pub(crate) fn state(library: &str) -> Result<Option<IndexState>> {
    let project = project()?;
    let fields = scope(library, &project)?;
    match backend()? {
        Database::Sqlite(path) => match sqlite_index(&path)? {
            Some(db) => sqlite_state(&db, &project, library),
            None => Ok(None),
        },
        Database::Postgres(url) => {
            let mut state = None;
            postgres_rows(
                &url,
                &fields,
                &format!(
                    "COPY (SELECT root, shelf_root, indexed_at, documents::text, {VECTORS_AT}
                    FROM benedict_index_state WHERE {SCOPE}) TO STDOUT;\n"
                ),
                &mut |row| {
                    state = Some(state_row(&row)?);
                    Ok(())
                },
            )?;
            Ok(state)
        }
    }
}

/// The hash of every indexed document, by path.
pub(crate) fn hashes(library: &str) -> Result<HashMap<String, String>> {
    column(library, "hash")
}

/// The title of every indexed document, by path.
pub(crate) fn titles(library: &str) -> Result<HashMap<String, String>> {
    column(library, "title")
}

/// One catalog column of every indexed document, by path.
fn column(library: &str, name: &'static str) -> Result<HashMap<String, String>> {
    let project = project()?;
    let fields = scope(library, &project)?;
    let mut hashes = HashMap::new();
    match backend()? {
        Database::Sqlite(path) => {
            if let Some(db) = sqlite_index(&path)? {
                let mut stmt = db
                    .prepare(&format!("SELECT path, {name} FROM benedict_catalog WHERE project=?1 AND library=?2"))
                    .map_err(sql_error)?;
                let rows = stmt
                    .query_map(params![project, library], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(sql_error)?;
                for row in rows {
                    let (path, hash) = row.map_err(sql_error)?;
                    hashes.insert(path, hash);
                }
            }
        }
        Database::Postgres(url) => postgres_rows(
            &url,
            &fields,
            &format!("COPY (SELECT path, {name} FROM benedict_catalog WHERE {SCOPE}) TO STDOUT;\n"),
            &mut |row| match <[String; 2]>::try_from(row) {
                Ok([path, hash]) => {
                    hashes.insert(path, hash);
                    Ok(())
                }
                Err(_) => Err("invalid catalog row".into()),
            },
        )?,
    }
    Ok(hashes)
}

/// The number of catalog rows and of distinct indexed words.
pub(crate) fn counts(library: &str) -> Result<(u64, u64)> {
    let project = project()?;
    let fields = scope(library, &project)?;
    match backend()? {
        Database::Sqlite(path) => match sqlite_index(&path)? {
            Some(db) => db
                .query_row(
                    "SELECT (SELECT count(*) FROM benedict_catalog WHERE project=?1 AND library=?2),
                    (SELECT count(DISTINCT word) FROM benedict_terms WHERE project=?1 AND library=?2)",
                    params![project, library],
                    |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
                )
                .map_err(sql_error),
            None => Ok((0, 0)),
        },
        Database::Postgres(url) => {
            let (mut catalog, mut words) = (0, HashSet::new());
            postgres_rows(
                &url,
                &fields,
                &format!(
                    "COPY (SELECT 'c', count(*)::text FROM benedict_catalog WHERE {SCOPE}) TO STDOUT;
                    COPY (SELECT 't', words FROM benedict_words WHERE {SCOPE}) TO STDOUT;\n"
                ),
                &mut |row| {
                    match row.as_slice() {
                        [kind, n] if kind == "c" => catalog = n.parse().map_err(|_| "invalid index count")?,
                        [_, line] => {
                            for word in line.split(' ').step_by(2) {
                                if !words.contains(word) {
                                    words.insert(word.to_owned());
                                }
                            }
                        }
                        _ => return Err("invalid index count".into()),
                    }
                    Ok(())
                },
            )?;
            Ok((catalog, words.len() as u64))
        }
    }
}

pub(crate) type Sink<'a> = dyn FnMut(IndexEntry) -> Result<()> + 'a;

/// Write a new index version in one transaction. `produce` sends each changed or removed document
/// to the sink and returns the version, or None when nothing changed; then nothing is written.
/// `reset` first removes the library's rows, for a first index or a moved wiki.
pub(crate) fn write(
    library: &str,
    reset: bool,
    produce: &mut dyn FnMut(&mut Sink<'_>) -> Result<Option<IndexState>>,
) -> Result<Option<IndexState>> {
    let project = project()?;
    let mut fields = scope(library, &project)?;
    match backend()? {
        Database::Sqlite(path) => {
            let mut db = sqlite(&path, true)?;
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            tx.execute_batch(&schema(true)).map_err(sql_error)?;
            if reset {
                for table in TABLES {
                    tx.execute(
                        &format!("DELETE FROM {table} WHERE project=?1 AND library=?2"),
                        params![project, library],
                    )
                    .map_err(sql_error)?;
                }
            }
            let state = {
                let mut remove = TABLES
                    .iter()
                    .map(|table| {
                        tx.prepare(&format!(
                            "DELETE FROM {table} WHERE project=?1 AND library=?2 AND path=?3"
                        ))
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(sql_error)?;
                let mut catalog = tx
                    .prepare(
                        "INSERT INTO benedict_catalog (project,library,path,title,summary,hash)
                        VALUES (?1,?2,?3,?4,?5,?6)",
                    )
                    .map_err(sql_error)?;
                let mut length = tx
                    .prepare(
                        "INSERT INTO benedict_lengths (project,library,path,length) VALUES (?1,?2,?3,?4)",
                    )
                    .map_err(sql_error)?;
                let mut term = tx
                    .prepare(
                        "INSERT INTO benedict_terms (project,library,word,path,freq) VALUES (?1,?2,?3,?4,?5)",
                    )
                    .map_err(sql_error)?;
                produce(&mut |entry| {
                    let path = match &entry {
                        IndexEntry::Document(doc) => &doc.path,
                        IndexEntry::Removed(path) => path,
                    };
                    for statement in &mut remove {
                        statement
                            .execute(params![project, library, path])
                            .map_err(sql_error)?;
                    }
                    if let IndexEntry::Document(doc) = &entry {
                        catalog
                            .execute(params![project, library, doc.path, doc.title, doc.summary, doc.hash])
                            .map_err(sql_error)?;
                        length
                            .execute(params![project, library, doc.path, doc.length as i64])
                            .map_err(sql_error)?;
                        for (word, freq) in &doc.terms {
                            term.execute(params![project, library, word, doc.path, *freq as i64])
                                .map_err(sql_error)?;
                        }
                    }
                    Ok(())
                })?
            };
            if let Some(state) = &state {
                tx.execute(
                    "INSERT INTO benedict_index_state (project,library,root,shelf_root,indexed_at,documents)
                    VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT (project, library) DO UPDATE SET
                    root=excluded.root, shelf_root=excluded.shelf_root,
                    indexed_at=excluded.indexed_at, documents=excluded.documents",
                    params![
                        project,
                        library,
                        state.root,
                        state.shelf_root,
                        state.indexed_at,
                        state.documents as i64
                    ],
                )
                .map_err(sql_error)?;
                tx.commit().map_err(sql_error)?;
            }
            Ok(state)
        }
        Database::Postgres(url) => {
            // Rows reach a temporary table through COPY while the documents are read. Reading them asks the database
            // too (the shelf text), over a connection that takes the index lock for its schema, so this transaction
            // takes that lock only when every document is in: held during COPY, it would wait for itself without end.
            let errors = tempfile::tempfile().map_err(io_error)?;
            let mut child = psql(&url)?
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(errors.try_clone().map_err(io_error)?)
                .spawn()
                .map_err(|e| format!("start PostgreSQL client: {e}"))?;
            fields.insert("reset", if reset { "1" } else { "0" });
            let mut head = String::new();
            pg_variables(&mut head, &fields);
            head.push_str("\\set VERBOSITY verbose\n");
            head.push_str(&postgres_schema());
            head.push_str(
                "BEGIN;
                CREATE TEMP TABLE benedict_staged (kind TEXT NOT NULL, path TEXT NOT NULL,
                    word TEXT NOT NULL, num BIGINT NOT NULL, title TEXT NOT NULL,
                    summary TEXT NOT NULL, hash TEXT NOT NULL) ON COMMIT DROP;
                COPY benedict_staged FROM STDIN;\n",
            );
            let mut input = std::io::BufWriter::new(child.stdin.take().ok_or("open psql stdin")?);
            let sent = (|| -> Result<Option<IndexState>> {
                input.write_all(head.as_bytes()).map_err(io_error)?;
                let state = produce(&mut |entry| match &entry {
                    IndexEntry::Document(doc) => {
                        let length = doc.length.to_string();
                        let words: Vec<String> = doc.terms.iter().map(|(word, freq)| format!("{word} {freq}")).collect();
                        let row = ["c", &doc.path, &words.join(" "), &length, &doc.title, &doc.summary, &doc.hash];
                        copy_line(&mut input, &row).map_err(io_error)
                    }
                    IndexEntry::Removed(path) => {
                        copy_line(&mut input, &["d", path, "", "0", "", "", ""]).map_err(io_error)
                    }
                })?;
                input.write_all(b"\\.\n").map_err(io_error)?;
                let Some(state) = state else {
                    input.write_all(b"ROLLBACK;\n").map_err(io_error)?;
                    input.flush().map_err(io_error)?;
                    return Ok(None);
                };
                let documents = state.documents.to_string();
                let mut tail =
                    String::from("DO $$ BEGIN PERFORM pg_advisory_xact_lock(hashtext('benedict_index')); END $$;\n");
                pg_variables(
                    &mut tail,
                    &Fields::from([
                        ("root", state.root.as_str()),
                        ("shelf_root", state.shelf_root.as_str()),
                        ("indexed_at", state.indexed_at.as_str()),
                        ("documents", documents.as_str()),
                    ]),
                );
                for table in POSTGRES_TABLES {
                    tail.push_str(&format!(
                        "DELETE FROM {table} WHERE {SCOPE} AND (:'reset'='1' OR path IN
                        (SELECT path FROM benedict_staged WHERE kind IN ('c','d')));\n"
                    ));
                }
                tail.push_str(
                    "INSERT INTO benedict_catalog (project,library,path,title,summary,hash)
                    SELECT :'project',:'library',path,title,summary,hash FROM benedict_staged WHERE kind='c';
                    INSERT INTO benedict_lengths (project,library,path,length)
                    SELECT :'project',:'library',path,num FROM benedict_staged WHERE kind='c';
                    INSERT INTO benedict_words (project,library,path,words)
                    SELECT :'project',:'library',path,word FROM benedict_staged WHERE kind='c' AND word<>'';
                    INSERT INTO benedict_index_state (project,library,root,shelf_root,indexed_at,documents)
                    VALUES (:'project',:'library',:'root',:'shelf_root',:'indexed_at',:'documents'::bigint)
                    ON CONFLICT (project, library) DO UPDATE SET root=EXCLUDED.root,
                    shelf_root=EXCLUDED.shelf_root, indexed_at=EXCLUDED.indexed_at,
                    documents=EXCLUDED.documents;
                    COMMIT;\n",
                );
                input.write_all(tail.as_bytes()).map_err(io_error)?;
                input.flush().map_err(io_error)?;
                Ok(Some(state))
            })();
            // Without COMMIT, closing the input ends the session and PostgreSQL rolls the transaction back.
            drop(input);
            let status = child.wait().map_err(io_error)?;
            psql_errors(status, errors)?;
            sent
        }
    }
}

/// What a loaded index needs to become the current one: the documents written since, and those that are gone.
pub(crate) struct Changes {
    pub state: IndexState,
    pub rows: Vec<IndexRow>,
    pub gone: Vec<String>,
}

/// The changes since an index whose documents had the hashes `had`, all from one version. None when there are more than
/// `most`, or when the database is not SQLite: then the index is loaded whole.
pub(crate) fn changes(library: &str, had: &HashMap<&str, &str>, most: usize) -> Result<Option<Changes>> {
    let project = project()?;
    let Database::Sqlite(path) = backend()? else { return Ok(None) };
    let Some(mut db) = sqlite_index(&path)? else { return Ok(None) };
    let tx = db.transaction().map_err(sql_error)?;
    let Some(state) = sqlite_state(&tx, &project, library)? else { return Ok(None) };
    let (mut changed, mut kept) = (Vec::new(), 0usize);
    {
        let mut stmt = tx
            .prepare("SELECT path, hash FROM benedict_catalog WHERE project=?1 AND library=?2")
            .map_err(sql_error)?;
        let mut found = stmt.query(params![project, library]).map_err(sql_error)?;
        while let Some(r) = found.next().map_err(sql_error)? {
            let path = r.get_ref(0).and_then(|v| Ok(v.as_str()?)).map_err(sql_error)?;
            let before = had.get(path);
            kept += usize::from(before.is_some());
            if before.copied() != Some(r.get_ref(1).and_then(|v| Ok(v.as_str()?)).map_err(sql_error)?) {
                changed.push(path.to_owned());
                if changed.len() > most {
                    return Ok(None);
                }
            }
        }
    }
    let mut gone = Vec::new();
    if kept < had.len() {
        let mut here = tx
            .prepare("SELECT 1 FROM benedict_catalog WHERE project=?1 AND library=?2 AND path=?3")
            .map_err(sql_error)?;
        for path in had.keys() {
            if !here.exists(params![project, library, path]).map_err(sql_error)? {
                gone.push((*path).to_owned());
            }
        }
        if gone.len() > most {
            return Ok(None);
        }
    }
    let vectors = has_table(&tx, "benedict_vectors")?;
    let mut rows = Vec::new();
    for path in changed {
        let at = params![project, library, path];
        rows.push(
            tx.query_row(
                "SELECT title, summary, hash FROM benedict_catalog WHERE project=?1 AND library=?2 AND path=?3",
                at,
                |r| Ok(IndexRow::Catalog { path: path.clone(), title: r.get(0)?, summary: r.get(1)?, hash: r.get(2)? }),
            )
            .map_err(sql_error)?,
        );
        rows.push(
            tx.query_row(
                "SELECT length FROM benedict_lengths WHERE project=?1 AND library=?2 AND path=?3",
                at,
                |r| Ok(IndexRow::Length { path: path.clone(), length: r.get::<_, i64>(0)? as u64 }),
            )
            .map_err(sql_error)?,
        );
        let mut each = |sql: &str, make: &dyn Fn(&rusqlite::Row<'_>) -> rusqlite::Result<IndexRow>| -> Result<()> {
            let mut stmt = tx.prepare_cached(sql).map_err(sql_error)?;
            let mut found = stmt.query(at).map_err(sql_error)?;
            while let Some(r) = found.next().map_err(sql_error)? {
                rows.push(make(r).map_err(sql_error)?);
            }
            Ok(())
        };
        each("SELECT word, freq FROM benedict_terms WHERE project=?1 AND library=?2 AND path=?3", &|r| {
            Ok(IndexRow::Term { path: path.clone(), word: r.get(0)?, freq: r.get::<_, i64>(1)? as u64 })
        })?;
        if vectors {
            each("SELECT vec FROM benedict_vectors WHERE project=?1 AND library=?2 AND path=?3 ORDER BY part", &|r| {
                Ok(IndexRow::Vector { path: path.clone(), vec: crate::embed::from_bytes(&r.get::<_, Vec<u8>>(0)?) })
            })?;
        }
    }
    Ok(Some(Changes { state, rows, gone }))
}

/// Hand every row of the library's current index to `row`: catalog rows first, then lengths,
/// then word counts, all from one version. None before the first index.
pub(crate) fn load(library: &str, row: &mut dyn FnMut(IndexRow) -> Result<()>) -> Result<Option<IndexState>> {
    let project = project()?;
    let fields = scope(library, &project)?;
    match backend()? {
        Database::Sqlite(path) => {
            let Some(mut db) = sqlite_index(&path)? else {
                return Ok(None);
            };
            let tx = db.transaction().map_err(sql_error)?;
            let Some(state) = sqlite_state(&tx, &project, library)? else {
                return Ok(None);
            };
            let mut each = |sql: &str,
                            make: &dyn Fn(&rusqlite::Row<'_>) -> rusqlite::Result<IndexRow>|
             -> Result<()> {
                let mut stmt = tx.prepare(sql).map_err(sql_error)?;
                let mut rows = stmt.query(params![project, library]).map_err(sql_error)?;
                while let Some(r) = rows.next().map_err(sql_error)? {
                    row(make(r).map_err(sql_error)?)?;
                }
                Ok(())
            };
            each(
                "SELECT path, title, summary, hash FROM benedict_catalog WHERE project=?1 AND library=?2",
                &|r| {
                    Ok(IndexRow::Catalog {
                        path: r.get(0)?,
                        title: r.get(1)?,
                        summary: r.get(2)?,
                        hash: r.get(3)?,
                    })
                },
            )?;
            each(
                "SELECT path, length FROM benedict_lengths WHERE project=?1 AND library=?2",
                &|r| {
                    Ok(IndexRow::Length {
                        path: r.get(0)?,
                        length: r.get::<_, i64>(1)? as u64,
                    })
                },
            )?;
            each(
                "SELECT path, word, freq FROM benedict_terms WHERE project=?1 AND library=?2",
                &|r| {
                    Ok(IndexRow::Term {
                        path: r.get(0)?,
                        word: r.get(1)?,
                        freq: r.get::<_, i64>(2)? as u64,
                    })
                },
            )?;
            if has_table(&tx, "benedict_vectors")? {
                each(
                    "SELECT path, vec FROM benedict_vectors WHERE project=?1 AND library=?2 ORDER BY path, part",
                    &|r| {
                        Ok(IndexRow::Vector {
                            path: r.get(0)?,
                            vec: crate::embed::from_bytes(&r.get::<_, Vec<u8>>(1)?),
                        })
                    },
                )?;
            }
            Ok(Some(state))
        }
        Database::Postgres(url) => {
            let mut state = None;
            let invalid = "invalid index row";
            postgres_rows(
                &url,
                &fields,
                &format!(
                    "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                    COPY (SELECT 's', root, shelf_root, indexed_at, documents::text, {VECTORS_AT}
                        FROM benedict_index_state WHERE {SCOPE}) TO STDOUT;
                    COPY (SELECT 'c', path, title, summary, hash FROM benedict_catalog WHERE {SCOPE}) TO STDOUT;
                    COPY (SELECT 'l', path, length::text FROM benedict_lengths WHERE {SCOPE}) TO STDOUT;
                    COPY (SELECT 't', path, words FROM benedict_words WHERE {SCOPE}) TO STDOUT;
                    COPY (SELECT 'v', path, encode(vec, 'hex') FROM (SELECT path, vec FROM benedict_vectors
                        WHERE {SCOPE} ORDER BY path, part OFFSET 0) v) TO STDOUT;
                    COMMIT;\n"
                ),
                &mut |mut fields| {
                    let kind = if fields.is_empty() { String::new() } else { fields.remove(0) };
                    if kind == "s" {
                        state = Some(state_row(&fields)?);
                        return Ok(());
                    }
                    if state.is_none() {
                        return Err(invalid.into());
                    }
                    let mut values = fields.into_iter();
                    let mut next = || values.next().ok_or(invalid);
                    row(match kind.as_str() {
                        "c" => IndexRow::Catalog {
                            path: next()?,
                            title: next()?,
                            summary: next()?,
                            hash: next()?,
                        },
                        "l" => IndexRow::Length {
                            path: next()?,
                            length: next()?.parse().map_err(|_| invalid)?,
                        },
                        "t" => {
                            let (path, words) = (next()?, next()?);
                            let mut words = words.split(' ');
                            while let Some(word) = words.next() {
                                let freq = words.next().and_then(|n| n.parse().ok()).ok_or(invalid)?;
                                row(IndexRow::Term { path: path.clone(), word: word.to_owned(), freq })?;
                            }
                            return Ok(());
                        }
                        "v" => IndexRow::Vector {
                            path: next()?,
                            vec: from_hex(&next()?).ok_or(invalid)?,
                        },
                        _ => return Err(invalid.into()),
                    })
                },
            )?;
            Ok(state)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_text_round_trips_tabs_newlines_and_backslashes() {
        let fields = ["a\tb", "line\none\r", "back\\slash", "", "plain 한글"];
        let mut out = Vec::new();
        copy_line(&mut out, &fields).unwrap();
        let line = String::from_utf8(out).unwrap();
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        assert_eq!(copy_fields(line.trim_end_matches('\n')), fields);
    }
}
