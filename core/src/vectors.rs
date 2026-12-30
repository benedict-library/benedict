//! Document vectors for semantic search. After indexing, the librarian embeds the documents whose
//! catalog hash changed, part by part, and keeps the vectors in the database next to the index.
//! The search room loads them with the index. Without `LIBRARY_EMBED_URL` nothing happens.
use crate::embed;
use crate::index_store::{self, SCOPE, copy_line, has_table, postgres_rows, postgres_schema, psql_errors, sql_error, vector_schema};
use crate::local::{Registry, read};
use crate::records::{Database, backend, pg_variables, project, psql, scope, sqlite};
use chrono::{SecondsFormat, Utc};
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

/// Characters per part, as the earlier Python embedding sync split documents.
pub(crate) const PART: usize = 1_000;
/// Parts per request: 16 parts took about 8 seconds on two cores, well inside the request wait.
const BATCH: usize = 16;
/// Parts per librarian cycle: about 0.5 s each on two cores is under 20 minutes a day; the rest
/// waits for the next cycle and search uses words for those documents meanwhile.
const PER_CYCLE: usize = 2_000;
/// Seconds per part on two cores without a GPU (16 parts in about 8 s): the prediction on a machine
/// that has no record of its own yet.
const SEED_PACE: f64 = 0.5;
/// Records kept per library. The slowest of them sets the wait; older ones age out, so a machine or
/// server that becomes faster is followed.
const PACE_RECORDS: usize = 50;
/// With fewer records than this the wait is widened further: the first records on a shared four-core
/// virtual machine were more than seven times the seed (3.7 s per part and more).
const FEW_RECORDS: usize = 5;
const FEW_WIDEN: f64 = 8.0;

/// How long one request of `parts` parts may take. There is no fixed limit: the wait is the
/// predicted time (median seconds per part in the answered records, or the seed) times a multiplier,
/// which is twice the largest actual÷predicted ratio in them, so no answered request would have been
/// cut, and wider while there are few. A cut request is recorded at the wait it had, a lower bound of
/// its time: the next wait adds that bound to the predicted wait, so cut after cut the wait grows by
/// adding, not multiplying (multiplied, eleven cuts of an unreachable server grew it past what a wait
/// can hold and the librarian stopped there each time it started).
fn wait_for(parts: usize, records: &[(f64, bool)]) -> Duration {
    wait_for_pace(parts, records, SEED_PACE)
}

/// The wait of `wait_for` for any work counted in parts, from its own records and seed (the librarian
/// reading shelf originals uses it with its reading records).
pub(crate) fn wait_for_pace(parts: usize, records: &[(f64, bool)], seed: f64) -> Duration {
    let usable = |(pace, _): &&(f64, bool)| pace.is_finite() && *pace > 0.0;
    let mut answered: Vec<f64> = records.iter().filter(usable).filter(|(_, cut)| !cut).map(|(p, _)| *p).collect();
    answered.sort_by(f64::total_cmp);
    let predicted = answered.get(answered.len() / 2).copied().unwrap_or(seed).max(f64::MIN_POSITIVE);
    let ratio = answered.last().map_or(1.0, |slowest| (slowest / predicted).max(1.0));
    let widen = if answered.len() < FEW_RECORDS { FEW_WIDEN } else { 1.0 };
    let cut = records.iter().filter(usable).filter(|(_, cut)| *cut).map(|(p, _)| *p).fold(0.0, f64::max);
    let seconds = parts.max(1) as f64 * (predicted * 2.0 * ratio * widen + cut);
    Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
}

/// The wait of one request to the embedding server. Libraries on one machine share that server and it
/// answers one request at a time, so a request may first wait for a whole batch of another library's
/// cycle: the wait covers that batch as well as its own parts. Without it a small request behind a
/// full batch can time out before its own embedding work begins.
fn request_wait(parts: usize, records: &[(f64, bool)]) -> Duration {
    wait_for(parts + BATCH, records)
}

/// A document's path, its hash and the vectors of its parts.
type Embedded = (String, String, Vec<Vec<f32>>);

/// A library's vectors in its database. PostgreSQL is reached through psql, as the index is.
pub(crate) struct Store<'a> {
    pub(crate) database: Place,
    pub(crate) project: &'a str,
    pub(crate) key: &'a str,
}

pub(crate) enum Place {
    Sqlite(Connection),
    Postgres(String),
}

impl<'a> Store<'a> {
    /// None before the library's first index.
    fn open(project: &'a str, key: &'a str) -> Result<Option<Self>> {
        let database = match backend()? {
            Database::Sqlite(path) => {
                let db = sqlite(&path, true)?;
                if !has_table(&db, "benedict_catalog")? {
                    return Ok(None);
                }
                db.execute_batch(&vector_schema(true)).map_err(sql_error)?;
                Place::Sqlite(db)
            }
            Database::Postgres(url) => {
                if index_store::state(key)?.is_none() {
                    return Ok(None);
                }
                Place::Postgres(url)
            }
        };
        Ok(Some(Store { database, project, key }))
    }

    /// Columns of this library's rows as text; `rest` continues the condition.
    fn list(&self, columns: &[&str], table: &str, rest: &str) -> Result<Vec<Vec<String>>> {
        self.list_with(columns, table, rest, &[])
    }

    /// As `list`, with values the condition names as psql does: :'name'.
    pub(crate) fn list_with(&self, columns: &[&str], table: &str, rest: &str, values: &[(&str, &str)]) -> Result<Vec<Vec<String>>> {
        let columns = columns.iter().map(|c| format!("CAST({c} AS TEXT)")).collect::<Vec<_>>();
        let select = format!("SELECT {} FROM {table} WHERE {SCOPE} {rest}", columns.join(", "));
        let mut fields = scope(self.key, self.project)?;
        fields.extend(values.iter().copied());
        match &self.database {
            Place::Sqlite(db) => {
                let mut stmt = db.prepare(&plain(&select)).map_err(sql_error)?;
                for (name, value) in &fields {
                    if let Some(i) = stmt.parameter_index(&format!(":{name}")).map_err(sql_error)? {
                        stmt.raw_bind_parameter(i, *value).map_err(sql_error)?;
                    }
                }
                let mut rows = stmt.raw_query();
                let mut out = Vec::new();
                while let Some(r) = rows.next().map_err(sql_error)? {
                    out.push((0..columns.len()).map(|i| r.get(i)).collect::<rusqlite::Result<Vec<String>>>().map_err(sql_error)?);
                }
                Ok(out)
            }
            Place::Postgres(url) => {
                let mut rows = Vec::new();
                postgres_rows(url, &fields, &format!("COPY ({select}) TO STDOUT;\n"), &mut |row| {
                    rows.push(row);
                    Ok(())
                })?;
                Ok(rows)
            }
        }
    }

    /// The first two columns as a map.
    fn pairs(&self, columns: [&str; 2], table: &str, rest: &str) -> Result<HashMap<String, String>> {
        let rows = self.list(&columns, table, rest)?;
        Ok(rows.into_iter().filter_map(|row| <[String; 2]>::try_from(row).ok()).map(|[a, b]| (a, b)).collect())
    }

    /// Changes in one transaction. A statement names its values as psql does: :'name'.
    pub(crate) fn change(&mut self, statements: &[&str], values: &[(&str, &str)]) -> Result<()> {
        let mut fields = scope(self.key, self.project)?;
        fields.extend(values.iter().copied());
        match &mut self.database {
            Place::Sqlite(db) => {
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(sql_error)?;
                for sql in statements {
                    let mut stmt = tx.prepare(&plain(sql)).map_err(sql_error)?;
                    for (name, value) in &fields {
                        if let Some(i) = stmt.parameter_index(&format!(":{name}")).map_err(sql_error)? {
                            stmt.raw_bind_parameter(i, *value).map_err(sql_error)?;
                        }
                    }
                    stmt.raw_execute().map_err(sql_error)?;
                }
                tx.commit().map_err(sql_error)
            }
            Place::Postgres(url) => {
                postgres_rows(url, &fields, &format!("BEGIN;\n{};\nCOMMIT;\n", statements.join(";\n")), &mut |_| Ok(()))
            }
        }
    }

    fn identity(&self) -> Result<Option<(String, usize)>> {
        let rows = self.list(&["model", "dim"], "benedict_vector_identity", "")?;
        Ok(rows.into_iter().next().map(|row| (row[0].clone(), row[1].parse().unwrap_or(0))))
    }

    /// The room reloads when this changes, once per cycle rather than once per document.
    fn name(&mut self, model: &str, dim: usize) -> Result<()> {
        let (dim, at) = (dim.to_string(), Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false));
        self.change(
            &["INSERT INTO benedict_vector_identity (project, library, model, dim, updated_at)
                VALUES (:'project', :'library', :'model', CAST(:'dim' AS INTEGER), :'at')
                ON CONFLICT (project, library) DO UPDATE SET model=excluded.model,
                dim=CASE WHEN excluded.dim > 0 THEN excluded.dim ELSE benedict_vector_identity.dim END,
                updated_at=excluded.updated_at"],
            &[("model", model), ("dim", &dim), ("at", &at)],
        )
    }

    /// Vectors from another model are not comparable with the next one's.
    fn forget(&mut self) -> Result<()> {
        let (vectors, identity) =
            (format!("DELETE FROM benedict_vectors WHERE {SCOPE}"), format!("DELETE FROM benedict_vector_identity WHERE {SCOPE}"));
        self.change(&[&vectors, &identity], &[])
    }

    fn remove(&mut self, path: &str) -> Result<()> {
        self.change(&[&format!("DELETE FROM benedict_vectors WHERE {SCOPE} AND path=:'path'")], &[("path", path)])
    }

    /// Put the documents' vectors in place of their earlier ones, all or none.
    fn put(&mut self, documents: &[Embedded]) -> Result<()> {
        match &mut self.database {
            Place::Sqlite(db) => {
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(sql_error)?;
                {
                    let mut clear = tx
                        .prepare("DELETE FROM benedict_vectors WHERE project=?1 AND library=?2 AND path=?3")
                        .map_err(sql_error)?;
                    let mut add = tx
                        .prepare("INSERT INTO benedict_vectors (project, library, path, part, hash, vec) VALUES (?1,?2,?3,?4,?5,?6)")
                        .map_err(sql_error)?;
                    for (path, hash, vectors) in documents {
                        clear.execute(rusqlite::params![self.project, self.key, path]).map_err(sql_error)?;
                        for (part, vector) in vectors.iter().enumerate() {
                            add.execute(rusqlite::params![self.project, self.key, path, part as i64, hash, embed::to_bytes(vector)])
                                .map_err(sql_error)?;
                        }
                    }
                }
                tx.commit().map_err(sql_error)
            }
            Place::Postgres(url) => {
                let err = |e: std::io::Error| e.to_string();
                let errors = tempfile::tempfile().map_err(err)?;
                let mut child = psql(url)?
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(errors.try_clone().map_err(err)?)
                    .spawn()
                    .map_err(|e| format!("start PostgreSQL client: {e}"))?;
                let mut head = String::new();
                pg_variables(&mut head, &scope(self.key, self.project)?);
                head.push_str("\\set VERBOSITY verbose\n");
                head.push_str(&postgres_schema());
                head.push_str(
                    "BEGIN;
                    CREATE TEMP TABLE benedict_embedded (path TEXT NOT NULL, part INTEGER NOT NULL, hash TEXT NOT NULL,
                        vec BYTEA NOT NULL) ON COMMIT DROP;
                    COPY benedict_embedded FROM STDIN;\n",
                );
                let mut input = std::io::BufWriter::new(child.stdin.take().ok_or("open psql stdin")?);
                let sent = (|| {
                    input.write_all(head.as_bytes())?;
                    for (path, hash, vectors) in documents {
                        for (part, vector) in vectors.iter().enumerate() {
                            let digits: String = embed::to_bytes(vector).iter().map(|b| format!("{b:02x}")).collect();
                            copy_line(&mut input, &[path, &part.to_string(), hash, &format!("\\x{digits}")])?;
                        }
                    }
                    let tail = format!(
                        "\\.
                        DELETE FROM benedict_vectors WHERE {SCOPE} AND path IN (SELECT path FROM benedict_embedded);
                        INSERT INTO benedict_vectors (project, library, path, part, hash, vec)
                        SELECT :'project', :'library', path, part, hash, vec FROM benedict_embedded;
                        COMMIT;\n"
                    );
                    input.write_all(tail.as_bytes())?;
                    input.flush()
                })();
                drop(input);
                let status = child.wait().map_err(err)?;
                psql_errors(status, errors)?;
                sent.map_err(err)
            }
        }
    }

    fn paces(&self) -> Result<Vec<(f64, bool)>> {
        let rows = self.list(&["seconds_per_part", "cut"], "benedict_embed_pace", "ORDER BY seq")?;
        rows.iter()
            .map(|row| Ok((row[0].parse().map_err(|_| "invalid pace record".to_string())?, row[1] != "0")))
            .collect()
    }

    fn record_pace(&mut self, records: &mut Vec<(f64, bool)>, pace: f64, cut: bool) -> Result<()> {
        let at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
        let old = format!(
            "DELETE FROM benedict_embed_pace WHERE {SCOPE} AND seq NOT IN
            (SELECT seq FROM benedict_embed_pace WHERE {SCOPE} ORDER BY seq DESC LIMIT {PACE_RECORDS})"
        );
        self.change(
            &[
                &format!(
                    "INSERT INTO benedict_embed_pace (project, library, seq, at, seconds_per_part, cut)
                    SELECT :'project', :'library', COALESCE(MAX(seq), 0) + 1, :'at', CAST(:'pace' AS DOUBLE PRECISION),
                    CAST(:'cut' AS INTEGER) FROM benedict_embed_pace WHERE {SCOPE}"
                ),
                &old,
            ],
            &[("at", &at), ("pace", &pace.to_string()), ("cut", if cut { "1" } else { "0" })],
        )?;
        records.push((pace, cut));
        if records.len() > PACE_RECORDS {
            records.remove(0);
        }
        Ok(())
    }
}

/// A statement for SQLite: psql's :'name' is :name there.
fn plain(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut rest = sql;
    while let Some((before, after)) = rest.split_once(":'") {
        let (name, tail) = after.split_once('\'').unwrap_or((after, ""));
        out.push_str(before);
        out.push(':');
        out.push_str(name);
        rest = tail;
    }
    out + rest
}

/// One request, and one more with the longer wait when the first was cut. A server that does not
/// answer the second either is left to the next cycle, which starts from the longer records, so a
/// slow server is waited on long enough and one that never answers is not waited on without end.
fn embed_batch(
    store: &mut Store<'_>,
    count: usize,
    send: &dyn Fn(Duration) -> Result<Vec<Vec<f32>>>,
    records: &mut Vec<(f64, bool)>,
    cuts: &mut usize,
) -> Result<std::result::Result<Vec<Vec<f32>>, String>> {
    let parts = count.max(1) as f64;
    let mut last = String::new();
    for _ in 0..2 {
        let wait = request_wait(count, records);
        let started = Instant::now();
        match send(wait) {
            Ok(v) => {
                store.record_pace(records, started.elapsed().as_secs_f64() / parts, false)?;
                return Ok(Ok(v));
            }
            Err(e) if embed::was_cut(&e) => {
                store.record_pace(records, wait.as_secs_f64() / parts, true)?;
                *cuts += 1;
                last = e;
            }
            Err(e) => return Ok(Err(e)),
        }
    }
    Ok(Err(last))
}

/// The librarian's vector step. Its status is `not_configured`, `ok`, `partial` (more documents
/// wait for the next cycle) or `failed` (the server could not be reached; the cycle goes on).
pub fn refresh(config: &Path, key: &str) -> Value {
    match run(config, key) {
        Ok(step) => step,
        Err(e) => json!({"status":"failed","error":e}),
    }
}

fn parts(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars.chunks(PART).map(|c| c.iter().collect()).collect()
}

/// The place of a document among those that wait: the latest day first; within a day the shorter pages first, so one long
/// list does not take a whole cycle from the others that came with it; then the latest time.
type Came = (std::cmp::Reverse<i64>, u64, std::cmp::Reverse<i64>);

fn came(path: &str, wiki: Option<&Path>, shelf: Option<&crate::shelf::Shelf>, read: &HashMap<String, (String, i64)>) -> Came {
    let (seconds, parts, time) = match path.strip_prefix("shelf:") {
        Some(name) => {
            let name = crate::passage::parse(name).map_or(name, |(original, ..)| original);
            match read.get(name) {
                Some((at, mtime)) => (chrono::DateTime::parse_from_rfc3339(at).map_or(*mtime, |t| t.timestamp()), 0, *mtime),
                None => {
                    let time = shelf.and_then(|s| crate::shelf::size_and_time(s, name).ok()).map_or(0, |(_, t)| t);
                    (time, 0, time)
                }
            }
        }
        None => {
            let found = wiki.and_then(|root| root.join(path).metadata().ok());
            let time = found.as_ref().and_then(|m| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            (time, found.map_or(0, |m| m.len() / PART as u64), time)
        }
    };
    (std::cmp::Reverse(seconds.div_euclid(86_400)), parts, std::cmp::Reverse(time))
}

fn run(config: &Path, key: &str) -> Result<Value> {
    let Some(url) = embed::url() else {
        return Ok(json!({"status":"not_configured"}));
    };
    let started = Instant::now();
    let reg = Registry::open(config)?;
    let shelf = reg.shelf(key)?;
    let project = project()?;
    let model = embed::model();
    let Some(mut store) = Store::open(&project, key)? else {
        return Ok(json!({"status":"ok","documents":0,"parts":0}));
    };
    let reset = store.identity()?.is_some_and(|(m, _)| m != model);
    if reset {
        store.forget()?;
    }
    let catalog: Vec<(String, String, String)> = store
        .list(&["path", "title", "hash"], "benedict_catalog", "ORDER BY path")?
        .into_iter()
        .filter_map(|row| <[String; 3]>::try_from(row).ok())
        .map(|[path, title, hash]| (path, title, hash))
        .collect();
    let have = store.pairs(["path", "hash"], "benedict_vectors", "AND part=0")?;
    // On one's own computer, without a GPU, an original whose passages are indexed is not embedded again as a whole: its
    // text is in them. On 40 questions to two projects the answer's sentence was shown for 24 with the passages alone and
    // 25 with both, and the text is embedded once instead of twice.
    let whole = if crate::care::own() { crate::passage::originals(catalog.iter().map(|(p, ..)| p.as_str())) } else { HashSet::new() };
    let wanted: Vec<&(String, String, String)> = catalog.iter().filter(|(p, ..)| !whole.contains(p.as_str())).collect();
    let indexed: HashSet<&str> = wanted.iter().map(|(p, _, _)| p.as_str()).collect();
    let removed: Vec<&String> = have.keys().filter(|p| !indexed.contains(p.as_str())).collect();
    let mut todo: Vec<&(String, String, String)> = wanted.into_iter().filter(|(p, _, h)| have.get(p) != Some(h)).collect();
    // Whole documents and the beginnings of long ones first: each is then found by meaning before its other passages.
    // Among them what came last first: it is what people ask about, and by path alone it waited behind every document left
    // from earlier cycles.
    if !todo.is_empty() {
        let root = reg.root(key).ok();
        let read = crate::shelf_text::times(key)?;
        todo.sort_by_cached_key(|(path, ..)| {
            let later = crate::passage::parse(path).is_some_and(|(_, first, _)| first > 1);
            (later, came(path, root.as_deref(), shelf.as_ref(), &read))
        });
    }
    // Inside a room on one's own computer a cycle embeds for its minute (care::embed_for) and leaves the rest to the next.
    let budget = crate::care::inside().then(crate::care::embed_for);
    let pictures = crate::shelf_text::pictures(key)?;
    let (mut shown, mut by_name) = (0usize, 0usize);
    let mut records = store.paces()?;
    let mut cuts = 0usize;
    let mut dim = 0usize;
    let (mut documents, mut done, mut skipped) = (0usize, 0usize, 0usize);
    let mut failure = None;
    // Documents left for the next cycle and why: unreadable now, or cut (the server did not answer in time).
    let mut left: Vec<(&str, &str)> = Vec::new();
    let mut cut_in_a_row = 0usize;
    for (doc, title, hash) in &todo {
        if match budget {
            Some(minute) => documents > 0 && started.elapsed() >= minute,
            None => done >= PER_CYCLE,
        } {
            break;
        }
        let text = match doc.strip_prefix("shelf:") {
            Some(name) => match &shelf {
                Some(root) => crate::shelf_text::text(root, key, name),
                None => Err("no shelf".into()),
            },
            None => read(&reg, key, doc, None).and_then(|v| {
                v["text"].as_str().map(str::to_owned).ok_or_else(|| "no text".to_string())
            }),
        };
        let Ok(text) = text else {
            // A document that cannot be read now is tried again next cycle.
            skipped += 1;
            left.push((doc, "unreadable"));
            continue;
        };
        let texts: Vec<String> = parts(&text).iter().map(|p| embed::document_text(title, p)).collect();
        let mut vectors = Vec::with_capacity(texts.len());
        let mut cut = None;
        // A picture is embedded together with its name and folders. One that cannot be converted, or that the server
        // refuses (a model that reads text only refuses them all), is found by its name.
        let picture = doc.strip_prefix("shelf:").filter(|name| pictures.contains(*name));
        if let (Some(name), Some(root)) = (picture, &shelf) {
            let bytes = match crate::shelf::open_original(root, name) {
                Ok(crate::shelf::Original::Binary(bytes, _)) => bytes,
                Ok(crate::shelf::Original::Text(text, _)) => text.into_bytes(),
                Err(_) => {
                    skipped += 1;
                    left.push((doc, "unreadable"));
                    continue;
                }
            };
            if let Ok(ready) = crate::picture::prepared(bytes, name) {
                let send = |wait| embed::embed_picture(&url, &texts[0], &ready, wait);
                match embed_batch(&mut store, 1, &send, &mut records, &mut cuts)? {
                    Ok(v) => vectors = v,
                    Err(e) if embed::was_cut(&e) => cut = Some(e),
                    Err(e) if embed::refused(&e) => {}
                    Err(e) => failure = Some(e),
                }
            }
            shown += usize::from(!vectors.is_empty());
            by_name += usize::from(vectors.is_empty() && cut.is_none() && failure.is_none());
        }
        let unsent = if vectors.is_empty() && cut.is_none() && failure.is_none() { &texts[..] } else { &[] };
        for batch in unsent.chunks(BATCH) {
            match embed_batch(&mut store, batch.len(), &|wait| embed::embed(&url, batch, wait), &mut records, &mut cuts)? {
                Ok(v) => vectors.extend(v),
                Err(e) if embed::was_cut(&e) => {
                    cut = Some(e);
                    break;
                }
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        if failure.is_some() {
            break;
        }
        if let Some(e) = cut {
            // One document the server did not answer in time is left with its reason and the next goes on;
            // its cut is recorded, so the next cycle waits longer for it. A second document in a row cut
            // means the server, not the document, is slow: the rest waits for the next cycle.
            left.push((doc, "cut"));
            cut_in_a_row += 1;
            if cut_in_a_row >= 2 {
                failure = Some(e);
                break;
            }
            continue;
        }
        cut_in_a_row = 0;
        dim = vectors[0].len();
        let count = vectors.len();
        store.put(&[(doc.clone(), hash.clone(), vectors)])?;
        documents += 1;
        done += count;
    }
    for doc in &removed {
        store.remove(doc)?;
    }
    if reset || documents > 0 || !removed.is_empty() {
        store.name(&model, dim)?;
    }
    let remaining = todo.len() - documents;
    let mut step = json!({"status": if failure.is_some() { "failed" } else if remaining > 0 { "partial" } else { "ok" },
        "model":model,"documents":documents,"parts":done,"removed":removed.len(),"remaining":remaining,
        "seconds":(started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0});
    if skipped > 0 {
        step["unreadable"] = json!(skipped);
    }
    if !pictures.is_empty() {
        step["pictures"] = json!(shown);
        step["pictures_by_name"] = json!(by_name);
    }
    if remaining > 0 {
        let count = |reason: &str| left.iter().filter(|(_, r)| *r == reason).count();
        step["left"] = json!({"cut":count("cut"),"unreadable":count("unreadable"),
            "not_tried":remaining - left.len(),
            "first":left.iter().take(10).map(|(p, r)| json!({"path":p,"reason":r})).collect::<Vec<_>>()});
    }
    if cuts > 0 {
        step["cut"] = json!(cuts);
    }
    if let Some(e) = failure {
        step["error"] = json!(e);
    }
    Ok(step)
}

/// Vectors another system already computed for these documents, kept instead of computed again.
/// The file is JSON Lines, one document a line: `path` (the wiki path), `hash` (SHA-256 of the file
/// the vector was computed from) and `vector`. A vector is kept only when that hash is the current
/// file's, as part 0 under the catalog's hash, so the librarian embeds only the documents left.
/// One library keeps one model: vectors from a model other than the library's are refused.
pub fn import(config: &Path, key: Option<&str>, args: &[String]) -> Result<Value> {
    let mut args = args.to_vec();
    let given = crate::option(&mut args, "--model")?
        .ok_or("import vectors needs --model NAME, the model that computed the vectors")?;
    let [file] = args.as_slice() else {
        return Err("import vectors needs one JSON Lines file, or - for standard input".into());
    };
    let model = embed::model();
    if given != model {
        return Err(format!(
            "these vectors come from {given} and this library embeds with {model}; one library keeps one model. \
            To keep them, install with --embed-url (the server that runs {given}) and --embed-model {given}; \
            otherwise the librarian embeds the documents with {model}"
        ));
    }
    let (key, root) = crate::local::selection(config, key)?;
    let project = project()?;
    let mut store = Store::open(&project, &key)?.ok_or("index the library first: benedict index")?;
    let identity = store.identity()?;
    if let Some((kept, _)) = &identity
        && *kept != model
    {
        return Err(format!("the library's vectors come from {kept}; run the librarian once so they follow {model}"));
    }
    let mut dim = identity.map_or(0, |(_, d)| d);
    let catalog = store.pairs(["path", "hash"], "benedict_catalog", "")?;
    let have = store.pairs(["path", "hash"], "benedict_vectors", "AND part=0")?;
    let reader: Box<dyn std::io::BufRead> = if file == "-" {
        Box::new(std::io::BufReader::new(std::io::stdin()))
    } else {
        Box::new(std::io::BufReader::new(std::fs::File::open(file).map_err(|e| format!("{file}: {e}"))?))
    };
    let (mut lines, mut not_indexed, mut changed, mut already, mut invalid) = (0, 0, 0, 0, 0usize);
    let mut seen = HashSet::new();
    let mut kept: Vec<Embedded> = Vec::new();
    for line in std::io::BufRead::lines(reader) {
        let line = line.map_err(|e| format!("{file}: {e}"))?;
        if line.trim().is_empty() {
            continue;
        }
        lines += 1;
        let row: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let vector: Option<Vec<f32>> = row["vector"]
            .as_array()
            .and_then(|v| v.iter().map(|x| x.as_f64().map(|f| f as f32)).collect());
        let (Some(doc), Some(hash), Some(vector)) = (row["path"].as_str(), row["hash"].as_str(), vector) else {
            invalid += 1;
            continue;
        };
        let vector = embed::normalized(vector);
        if vector.is_empty() || vector.iter().all(|x| *x == 0.0) || vector.iter().any(|x| !x.is_finite()) {
            invalid += 1;
            continue;
        }
        if dim == 0 {
            dim = vector.len();
        }
        if vector.len() != dim {
            // Nothing is kept: the vectors are written after the last line.
            return Err(format!(
                "line {lines}: a vector of {} numbers, and this library's vectors have {dim}",
                vector.len()
            ));
        }
        let Some(current) = catalog.get(doc) else {
            not_indexed += 1;
            continue;
        };
        if have.get(doc) == Some(current) || !seen.insert(doc.to_owned()) {
            already += 1;
            continue;
        }
        let same = hash.eq_ignore_ascii_case(current)
            || (!doc.starts_with("shelf:")
                && std::fs::read(root.join(doc))
                    .is_ok_and(|bytes| hash.eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(&bytes)))));
        if !same {
            changed += 1;
            continue;
        }
        kept.push((doc.to_owned(), current.clone(), vec![vector]));
    }
    let imported = kept.len();
    if imported > 0 {
        store.put(&kept)?;
        store.name(&model, dim)?;
    }
    let with_vectors = store.list(&["path"], "benedict_vectors", "AND part=0")?.len();
    Ok(json!({"status":"ok","library":key,"model":model,"dim":dim,"lines":lines,"imported":imported,
        "skipped":{"not_indexed":not_indexed,"changed":changed,"already":already,"invalid":invalid},
        "documents":catalog.len(),"with_vectors":with_vectors}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_follows_the_records_and_has_no_fixed_limit() {
        // No records: the seed, widened for a machine not yet measured.
        assert_eq!(wait_for(16, &[]), Duration::from_secs_f64(16.0 * 0.5 * 2.0 * 8.0));
        // Enough records: twice the slowest recorded pace, whatever its size.
        let records = [(1.0, false), (1.0, false), (1.0, false), (1.0, false), (4.0, false)];
        assert_eq!(wait_for(16, &records), Duration::from_secs_f64(16.0 * 4.0 * 2.0));
        let slow = [(30.0, false); 5];
        assert!(wait_for(16, &slow) > Duration::from_secs(900));
    }

    #[test]
    fn a_small_request_waits_for_a_full_batch_of_another_library_ahead_of_it() {
        let records = [(0.08, false); 5];
        let batch_ahead = Duration::from_secs_f64(BATCH as f64 * 0.08);
        let own = Duration::from_secs_f64(2.0 * 0.08);
        assert!(wait_for(2, &records) < batch_ahead, "the old wait cut a request queued behind a batch");
        assert!(request_wait(2, &records) >= batch_ahead + own);
    }

    #[test]
    fn a_cut_is_kept_as_a_lower_bound_and_old_records_age_out() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(&vector_schema(true)).unwrap();
        let mut store = Store { database: Place::Sqlite(db), project: "p", key: "main" };
        let mut records = Vec::new();
        store.record_pace(&mut records, 2.0, true).unwrap();
        assert!(wait_for(16, &records) >= Duration::from_secs_f64(16.0 * 2.0 * 2.0));
        for _ in 0..PACE_RECORDS + 10 {
            store.record_pace(&mut records, 0.5, false).unwrap();
        }
        assert_eq!(store.paces().unwrap().len(), PACE_RECORDS);
        assert_eq!(records.len(), PACE_RECORDS);
    }

    #[test]
    fn cut_after_cut_the_wait_grows_by_adding_not_multiplying() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(&vector_schema(true)).unwrap();
        let mut store = Store { database: Place::Sqlite(db), project: "p", key: "main" };
        let mut records = Vec::new();
        let first = wait_for(16, &records);
        for _ in 0..11 {
            let wait = wait_for(16, &records);
            store.record_pace(&mut records, wait.as_secs_f64() / 16.0, true).unwrap();
        }
        let last = wait_for(16, &records);
        assert!(last <= first * 13, "eleven cuts took the wait from {first:?} to {last:?}");
    }

    #[test]
    fn documents_split_into_parts_of_a_thousand_characters() {
        assert_eq!(super::parts(""), vec![String::new()]);
        let text: String = "가".repeat(2_500);
        let parts = super::parts(&text);
        assert_eq!(parts.iter().map(|p| p.chars().count()).collect::<Vec<_>>(), [1_000, 1_000, 500]);
    }
}
