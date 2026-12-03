//! Document vectors for semantic search. After indexing, the librarian embeds the documents whose
//! catalog hash changed, part by part, and keeps the vectors in the database next to the index.
//! The search room loads them with the index. Without `LIBRARY_EMBED_URL` nothing happens.
use crate::embed;
use crate::index_store::{VECTOR_SCHEMA, WRITE_WAIT, has_table, sql_error};
use crate::local::{Registry, read};
use crate::records::{Database, backend, project, sqlite};
use chrono::{SecondsFormat, Utc};
use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;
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
/// predicted time (median seconds per part in the records, or the seed) times a multiplier, which is
/// twice the largest actual÷predicted ratio in the records, so no recorded request would have been
/// cut, and wider while there are few records. A cut request is recorded at the wait it had, a lower
/// bound of its time, so the next wait is longer.
fn wait_for(parts: usize, records: &[f64]) -> Duration {
    wait_for_pace(parts, records, SEED_PACE)
}

/// The wait of `wait_for` for any work counted in parts, from its own records and seed (the librarian
/// reading shelf originals uses it with its reading records).
pub(crate) fn wait_for_pace(parts: usize, records: &[f64], seed: f64) -> Duration {
    let mut sorted = records.to_vec();
    sorted.sort_by(f64::total_cmp);
    let predicted = sorted.get(sorted.len() / 2).copied().unwrap_or(seed).max(f64::MIN_POSITIVE);
    let ratio = sorted.last().map_or(1.0, |slowest| (slowest / predicted).max(1.0));
    let widen = if records.len() < FEW_RECORDS { FEW_WIDEN } else { 1.0 };
    Duration::from_secs_f64(parts.max(1) as f64 * predicted * 2.0 * ratio * widen)
}

/// The wait of one request to the embedding server. Libraries on one machine share that server and it
/// answers one request at a time, so a request may first wait for a whole batch of another library's
/// cycle: the wait covers that batch as well as its own parts. Without it a small request behind a
/// full batch can time out before its own embedding work begins.
fn request_wait(parts: usize, records: &[f64]) -> Duration {
    wait_for(parts + BATCH, records)
}

fn paces(db: &rusqlite::Connection, project: &str, key: &str) -> Result<Vec<f64>> {
    let mut stmt = db
        .prepare("SELECT seconds_per_part FROM benedict_embed_pace WHERE project=?1 AND library=?2 ORDER BY seq")
        .map_err(sql_error)?;
    stmt.query_map(params![project, key], |r| r.get(0))
        .map_err(sql_error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(sql_error)
}

fn record_pace(db: &rusqlite::Connection, project: &str, key: &str, records: &mut Vec<f64>, pace: f64, cut: bool) -> Result<()> {
    let at = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    db.execute(
        "INSERT INTO benedict_embed_pace (project, library, seq, at, seconds_per_part, cut) VALUES (?1,?2,
        (SELECT COALESCE(MAX(seq), 0) + 1 FROM benedict_embed_pace WHERE project=?1 AND library=?2),?3,?4,?5)",
        params![project, key, at, pace, cut],
    )
    .map_err(sql_error)?;
    db.execute(
        "DELETE FROM benedict_embed_pace WHERE project=?1 AND library=?2 AND seq NOT IN
        (SELECT seq FROM benedict_embed_pace WHERE project=?1 AND library=?2 ORDER BY seq DESC LIMIT ?3)",
        params![project, key, PACE_RECORDS as i64],
    )
    .map_err(sql_error)?;
    records.push(pace);
    if records.len() > PACE_RECORDS {
        records.remove(0);
    }
    Ok(())
}

/// One request, and one more with the longer wait when the first was cut. A server that does not
/// answer the second either is left to the next cycle, which starts from the longer records, so a
/// slow server is waited on long enough and one that never answers is not waited on without end.
fn embed_batch(
    db: &rusqlite::Connection,
    (url, project, key): (&str, &str, &str),
    batch: &[String],
    records: &mut Vec<f64>,
    cuts: &mut usize,
) -> Result<std::result::Result<Vec<Vec<f32>>, String>> {
    let parts = batch.len().max(1) as f64;
    let mut last = String::new();
    for _ in 0..2 {
        let wait = request_wait(batch.len(), records);
        let started = Instant::now();
        match embed::embed(url, batch, wait) {
            Ok(v) => {
                record_pace(db, project, key, records, started.elapsed().as_secs_f64() / parts, false)?;
                return Ok(Ok(v));
            }
            Err(e) if embed::was_cut(&e) => {
                record_pace(db, project, key, records, wait.as_secs_f64() / parts, true)?;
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

fn run(config: &Path, key: &str) -> Result<Value> {
    let Some(url) = embed::url() else {
        return Ok(json!({"status":"not_configured"}));
    };
    let Database::Sqlite(path) = backend()? else {
        return Ok(json!({"status":"not_configured","reason":"semantic search uses the SQLite database"}));
    };
    let started = Instant::now();
    let reg = Registry::open(config)?;
    let shelf = reg.shelf_root(key)?;
    let project = project()?;
    let model = embed::model();
    let mut db = sqlite(&path, true)?;
    db.busy_timeout(WRITE_WAIT).map_err(sql_error)?;
    if !has_table(&db, "benedict_catalog")? {
        return Ok(json!({"status":"ok","documents":0,"parts":0}));
    }
    db.execute_batch(VECTOR_SCHEMA).map_err(sql_error)?;
    let identity: Option<String> = {
        use rusqlite::OptionalExtension as _;
        db.query_row(
            "SELECT model FROM benedict_vector_identity WHERE project=?1 AND library=?2",
            params![project, key],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql_error)?
    };
    // Vectors from another model are not comparable with this one's.
    let reset = identity.as_ref().is_some_and(|m| *m != model);
    if reset {
        let tx = db.transaction().map_err(sql_error)?;
        tx.execute("DELETE FROM benedict_vectors WHERE project=?1 AND library=?2", params![project, key])
            .map_err(sql_error)?;
        tx.execute(
            "DELETE FROM benedict_vector_identity WHERE project=?1 AND library=?2",
            params![project, key],
        )
        .map_err(sql_error)?;
        tx.commit().map_err(sql_error)?;
    }
    let catalog: Vec<(String, String, String)> = {
        let mut stmt = db
            .prepare("SELECT path, title, hash FROM benedict_catalog WHERE project=?1 AND library=?2 ORDER BY path")
            .map_err(sql_error)?;
        stmt.query_map(params![project, key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(sql_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql_error)?
    };
    let have: HashMap<String, String> = {
        let mut stmt = db
            .prepare("SELECT path, hash FROM benedict_vectors WHERE project=?1 AND library=?2 AND part=0")
            .map_err(sql_error)?;
        stmt.query_map(params![project, key], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(sql_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql_error)?
    };
    let indexed: HashSet<&str> = catalog.iter().map(|(p, _, _)| p.as_str()).collect();
    let removed: Vec<&String> = have.keys().filter(|p| !indexed.contains(p.as_str())).collect();
    let todo: Vec<&(String, String, String)> = catalog
        .iter()
        .filter(|(p, _, h)| have.get(p) != Some(h))
        .collect();
    let mut records = paces(&db, &project, key)?;
    let mut cuts = 0usize;
    let mut dim = 0usize;
    let (mut documents, mut done, mut skipped) = (0usize, 0usize, 0usize);
    let mut failure = None;
    // Documents left for the next cycle and why: unreadable now, or cut (the server did not answer in time).
    let mut left: Vec<(&str, &str)> = Vec::new();
    let mut cut_in_a_row = 0usize;
    for (doc, title, hash) in &todo {
        if done >= PER_CYCLE {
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
        for batch in texts.chunks(BATCH) {
            match embed_batch(&db, (&url, &project, key), batch, &mut records, &mut cuts)? {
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
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        tx.execute(
            "DELETE FROM benedict_vectors WHERE project=?1 AND library=?2 AND path=?3",
            params![project, key, doc],
        )
        .map_err(sql_error)?;
        for (part, vector) in vectors.iter().enumerate() {
            tx.execute(
                "INSERT INTO benedict_vectors (project, library, path, part, hash, vec) VALUES (?1,?2,?3,?4,?5,?6)",
                params![project, key, doc, part as i64, hash, embed::to_bytes(vector)],
            )
            .map_err(sql_error)?;
        }
        tx.commit().map_err(sql_error)?;
        documents += 1;
        done += vectors.len();
    }
    let changed = reset || documents > 0 || !removed.is_empty();
    {
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        for doc in &removed {
            tx.execute(
                "DELETE FROM benedict_vectors WHERE project=?1 AND library=?2 AND path=?3",
                params![project, key, doc],
            )
            .map_err(sql_error)?;
        }
        // The room reloads when this changes, once per cycle rather than once per document.
        if changed {
            tx.execute(
                "INSERT INTO benedict_vector_identity (project, library, model, dim, updated_at)
                VALUES (?1,?2,?3,?4,?5) ON CONFLICT (project, library) DO UPDATE SET
                model=excluded.model, dim=CASE WHEN excluded.dim > 0 THEN excluded.dim ELSE dim END,
                updated_at=excluded.updated_at",
                params![project, key, model, dim as i64, Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false)],
            )
            .map_err(sql_error)?;
        }
        tx.commit().map_err(sql_error)?;
    }
    let remaining = todo.len() - documents;
    let mut step = json!({"status": if failure.is_some() { "failed" } else if remaining > 0 { "partial" } else { "ok" },
        "model":model,"documents":documents,"parts":done,"removed":removed.len(),"remaining":remaining,
        "seconds":(started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0});
    if skipped > 0 {
        step["unreadable"] = json!(skipped);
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
    let Database::Sqlite(path) = backend()? else {
        return Err("semantic search uses the SQLite database".into());
    };
    let (key, root) = crate::local::selection(config, key)?;
    let project = project()?;
    let mut db = sqlite(&path, true)?;
    db.busy_timeout(WRITE_WAIT).map_err(sql_error)?;
    if !has_table(&db, "benedict_catalog")? {
        return Err("index the library first: benedict index".into());
    }
    db.execute_batch(VECTOR_SCHEMA).map_err(sql_error)?;
    let identity: Option<(String, i64)> = {
        use rusqlite::OptionalExtension as _;
        db.query_row(
            "SELECT model, dim FROM benedict_vector_identity WHERE project=?1 AND library=?2",
            params![project, key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(sql_error)?
    };
    if let Some((kept, _)) = &identity
        && *kept != model
    {
        return Err(format!("the library's vectors come from {kept}; run the librarian once so they follow {model}"));
    }
    let mut dim = identity.map_or(0, |(_, d)| d.max(0) as usize);
    let catalog: HashMap<String, String> = {
        let mut stmt = db
            .prepare("SELECT path, hash FROM benedict_catalog WHERE project=?1 AND library=?2")
            .map_err(sql_error)?;
        stmt.query_map(params![project, key], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(sql_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql_error)?
    };
    let have: HashMap<String, String> = {
        let mut stmt = db
            .prepare("SELECT path, hash FROM benedict_vectors WHERE project=?1 AND library=?2 AND part=0")
            .map_err(sql_error)?;
        stmt.query_map(params![project, key], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(sql_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql_error)?
    };
    let reader: Box<dyn std::io::BufRead> = if file == "-" {
        Box::new(std::io::BufReader::new(std::io::stdin()))
    } else {
        Box::new(std::io::BufReader::new(std::fs::File::open(file).map_err(|e| format!("{file}: {e}"))?))
    };
    let (mut lines, mut imported, mut not_indexed, mut changed, mut already, mut invalid) = (0, 0, 0, 0, 0, 0usize);
    let mut seen = HashSet::new();
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sql_error)?;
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
            // Nothing is kept: the transaction ends here.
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
        tx.execute(
            "DELETE FROM benedict_vectors WHERE project=?1 AND library=?2 AND path=?3",
            params![project, key, doc],
        )
        .map_err(sql_error)?;
        tx.execute(
            "INSERT INTO benedict_vectors (project, library, path, part, hash, vec) VALUES (?1,?2,?3,0,?4,?5)",
            params![project, key, doc, current, embed::to_bytes(&vector)],
        )
        .map_err(sql_error)?;
        imported += 1;
    }
    if imported > 0 {
        // The room reloads when this changes.
        tx.execute(
            "INSERT INTO benedict_vector_identity (project, library, model, dim, updated_at)
            VALUES (?1,?2,?3,?4,?5) ON CONFLICT (project, library) DO UPDATE SET
            model=excluded.model, dim=excluded.dim, updated_at=excluded.updated_at",
            params![project, key, model, dim as i64, Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false)],
        )
        .map_err(sql_error)?;
    }
    let with_vectors: i64 = tx
        .query_row(
            "SELECT COUNT(DISTINCT path) FROM benedict_vectors WHERE project=?1 AND library=?2",
            params![project, key],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    tx.commit().map_err(sql_error)?;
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
        let records = [1.0, 1.0, 1.0, 1.0, 4.0];
        assert_eq!(wait_for(16, &records), Duration::from_secs_f64(16.0 * 4.0 * 2.0));
        let slow = [30.0; 5];
        assert!(wait_for(16, &slow) > Duration::from_secs(900));
    }

    #[test]
    fn a_small_request_waits_for_a_full_batch_of_another_library_ahead_of_it() {
        let records = [0.08; 5];
        let batch_ahead = Duration::from_secs_f64(BATCH as f64 * 0.08);
        let own = Duration::from_secs_f64(2.0 * 0.08);
        assert!(wait_for(2, &records) < batch_ahead, "the old wait cut a request queued behind a batch");
        assert!(request_wait(2, &records) >= batch_ahead + own);
    }

    #[test]
    fn a_cut_is_kept_as_a_lower_bound_and_old_records_age_out() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(VECTOR_SCHEMA).unwrap();
        let mut records = Vec::new();
        record_pace(&db, "p", "main", &mut records, 2.0, true).unwrap();
        assert!(wait_for(16, &records) >= Duration::from_secs_f64(16.0 * 2.0 * 2.0));
        for _ in 0..PACE_RECORDS + 10 {
            record_pace(&db, "p", "main", &mut records, 0.5, false).unwrap();
        }
        assert_eq!(paces(&db, "p", "main").unwrap().len(), PACE_RECORDS);
        assert_eq!(records.len(), PACE_RECORDS);
    }

    #[test]
    fn documents_split_into_parts_of_a_thousand_characters() {
        assert_eq!(super::parts(""), vec![String::new()]);
        let text: String = "가".repeat(2_500);
        let parts = super::parts(&text);
        assert_eq!(parts.iter().map(|p| p.chars().count()).collect::<Vec<_>>(), [1_000, 1_000, 500]);
    }
}
