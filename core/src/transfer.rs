//! Move a library's database from SQLite to PostgreSQL: `benedict import database FILE` copies this project's records with
//! their numbers, the index and the vectors in one transaction, so nothing is indexed or embedded again and a filed page
//! still names its record. The SQLite file is only read.
use crate::index_store::{copy_line, postgres_rows, postgres_schema, psql_errors};
use crate::records::{self, Database, Fields, backend, pg_variables, project, psql};
use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde_json::{Value, json};
use std::{io::Write, path::Path, process::Stdio};

type Result<T> = std::result::Result<T, String>;

const TABLES: [&str; 10] = [
    "benedict_room_records",
    "benedict_catalog",
    "benedict_lengths",
    "benedict_words",
    "benedict_index_state",
    "benedict_vectors",
    "benedict_vector_identity",
    "benedict_embed_pace",
    "benedict_shelf_text",
    "benedict_read_pace",
];

fn sql(e: rusqlite::Error) -> String {
    format!("SQLite database: {e}")
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}

/// A table's columns, none when the file has no such table.
fn columns(db: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = db.prepare(&format!("SELECT name FROM pragma_table_info('{table}')")).map_err(sql)?;
    stmt.query_map([], |r| r.get(0)).map_err(sql)?.collect::<rusqlite::Result<_>>().map_err(sql)
}

fn count(url: &str, project: &str, table: &str) -> Result<u64> {
    let mut found = 0;
    let query = format!("COPY (SELECT count(*)::text FROM {table} WHERE project=:'project') TO STDOUT;\n");
    postgres_rows(url, &Fields::from([("project", project)]), &query, &mut |row| {
        found = row.first().and_then(|n| n.parse().ok()).ok_or("invalid row count")?;
        Ok(())
    })?;
    Ok(found)
}

pub fn import(file: &str) -> Result<Value> {
    let Database::Postgres(url) = backend()? else {
        return Err("import database copies into PostgreSQL: set LIBRARY_DB_URL_FILE (or LIBRARY_DB_URL) first".into());
    };
    let project = project()?;
    let db = Connection::open_with_flags(Path::new(file), OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| format!("{file}: {e}"))?;
    records::initialize()?;
    for table in TABLES {
        if count(&url, &project, table)? > 0 {
            return Err(format!("PostgreSQL already has rows of {project} in {table}; import database fills an empty place only"));
        }
    }
    let errors = tempfile::tempfile().map_err(io)?;
    let mut child = psql(&url)?
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(errors.try_clone().map_err(io)?)
        .spawn()
        .map_err(|e| format!("start PostgreSQL client: {e}"))?;
    let mut input = std::io::BufWriter::with_capacity(1 << 20, child.stdin.take().ok_or("open psql stdin")?);
    let sent = send(&db, &project, &mut input);
    drop(input);
    let status = child.wait().map_err(io)?;
    psql_errors(status, errors)?;
    let copied = sent?;
    let mut tables = json!({});
    for (table, rows) in copied {
        let there = count(&url, &project, table)?;
        if there != rows {
            return Err(format!("{table}: {rows} rows were sent and PostgreSQL has {there}"));
        }
        tables[table] = json!(rows);
    }
    Ok(json!({"status":"ok","from":file,"project":project,"tables":tables}))
}

/// Every table in one transaction. An error leaves out the COMMIT, and PostgreSQL rolls back when the input ends.
fn send(db: &Connection, project: &str, out: &mut impl Write) -> Result<Vec<(&'static str, u64)>> {
    let mut head = String::new();
    pg_variables(&mut head, &Fields::from([("project", project)]));
    head.push_str("\\set VERBOSITY verbose\n");
    head.push_str(&postgres_schema());
    head.push_str("BEGIN;\n");
    out.write_all(head.as_bytes()).map_err(io)?;
    let mut copied = Vec::new();
    for table in TABLES {
        if table == "benedict_words" {
            copied.push((table, words(db, project, out)?));
            continue;
        }
        let columns = columns(db, table)?;
        if columns.is_empty() {
            copied.push((table, 0));
            continue;
        }
        let names = columns.join(", ");
        writeln!(out, "COPY {table} ({names}) FROM STDIN;").map_err(io)?;
        let mut stmt = db.prepare(&format!("SELECT {names} FROM {table} WHERE project=?1")).map_err(sql)?;
        let mut rows = stmt.query([project]).map_err(sql)?;
        let mut n = 0;
        while let Some(row) = rows.next().map_err(sql)? {
            let fields: Vec<String> =
                (0..columns.len()).map(|i| row.get_ref(i).map(field)).collect::<rusqlite::Result<_>>().map_err(sql)?;
            copy_line(out, &fields.iter().map(String::as_str).collect::<Vec<_>>()).map_err(io)?;
            n += 1;
        }
        out.write_all(b"\\.\n").map_err(io)?;
        copied.push((table, n));
    }
    if copied.iter().all(|(_, n)| *n == 0) {
        return Err(format!("the SQLite database holds nothing of project {project} (LIBRARY_PROJECT)"));
    }
    out.write_all(
        b"SELECT setval(pg_get_serial_sequence('benedict_room_records', 'id'),
            GREATEST((SELECT COALESCE(MAX(id), 0) FROM benedict_room_records), 1));
        COMMIT;\n",
    )
    .map_err(io)?;
    out.flush().map_err(io)?;
    Ok(copied)
}

/// The words of each document in one row, as PostgreSQL keeps them (see index_store::schema).
fn words(db: &Connection, project: &str, out: &mut impl Write) -> Result<u64> {
    if columns(db, "benedict_terms")?.is_empty() {
        return Ok(0);
    }
    writeln!(out, "COPY benedict_words (project, library, path, words) FROM STDIN;").map_err(io)?;
    let mut stmt = db
        .prepare("SELECT library, path, word, freq FROM benedict_terms WHERE project=?1 ORDER BY library, path")
        .map_err(sql)?;
    let mut rows = stmt.query([project]).map_err(sql)?;
    let mut document: Option<(String, String)> = None;
    let (mut line, mut n) = (String::new(), 0);
    while let Some(row) = rows.next().map_err(sql)? {
        let next = (row.get::<_, String>(0).map_err(sql)?, row.get::<_, String>(1).map_err(sql)?);
        if document.as_ref() != Some(&next) {
            if let Some((library, path)) = document.replace(next) {
                copy_line(out, &[project, &library, &path, &line]).map_err(io)?;
                n += 1;
            }
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&format!("{} {}", row.get::<_, String>(2).map_err(sql)?, row.get::<_, i64>(3).map_err(sql)?));
    }
    if let Some((library, path)) = document {
        copy_line(out, &[project, &library, &path, &line]).map_err(io)?;
        n += 1;
    }
    out.write_all(b"\\.\n").map_err(io)?;
    Ok(n)
}

/// A value as COPY reads it. PostgreSQL text holds no NUL; one in a record becomes the replacement character.
fn field(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => String::new(),
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(n) => n.to_string(),
        ValueRef::Text(t) => String::from_utf8_lossy(t).replace('\0', "\u{fffd}"),
        ValueRef::Blob(b) => b.iter().fold(String::from("\\x"), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        }),
    }
}

