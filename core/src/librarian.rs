//! Native maintenance for a file-backed wiki and shared Rust room service.
use crate::{backup, evaluation, local, option, records};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

/// While it waits for its next cycle the librarian looks for a request this often: one file check a second, so a
/// cycle outside the schedule starts within a second of the request.
const CHECK: Duration = Duration::from_secs(1);

fn request_file() -> std::path::PathBuf {
    crate::rooms::data_dir().join("reindex.request")
}

/// Asks the librarian for a cycle now. A search does this when a shelf original among its hits changed since the
/// index. The search goes on whether or not the request can be written.
pub(crate) fn request() {
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(request_file());
}

/// Takes the request, if there is one.
fn requested() -> bool {
    std::fs::remove_file(request_file()).is_ok()
}

/// How often the librarian looks at the wiki folders while it waits, from `LIBRARY_WATCH_SECONDS`; 0 turns it
/// off. A page written outside Benedict (a copy, a sync, an editor) starts a cycle within this time. Each look
/// lists the folders only: on a wiki of 20,981 pages in 16 folders a full listing took 0.22 seconds, so a look
/// every 30 seconds costs under 1% of one core while a page waits at most half a minute.
fn watch() -> Result<Option<Duration>> {
    match std::env::var("LIBRARY_WATCH_SECONDS").unwrap_or_default().trim() {
        "" => Ok(Some(Duration::from_secs(30))),
        "0" => Ok(None),
        n => n
            .parse::<u64>()
            .map(|s| Some(Duration::from_secs(s)))
            .map_err(|_| "LIBRARY_WATCH_SECONDS must be a number of seconds; 0 turns it off".into()),
    }
}

/// Why a wait ended early, and which libraries the extra cycle is for: a request (all of them), or a page added,
/// removed or renamed in a wiki (the libraries whose wiki changed).
fn rest(
    interval: Duration,
    config: &Path,
    keys: &[String],
    watch: Option<Duration>,
    marks: &[Option<[u8; 32]>],
) -> Option<(&'static str, Vec<usize>)> {
    let until = Instant::now() + interval;
    let mut look = watch.map(|w| Instant::now() + w);
    loop {
        if requested() {
            return Some(("request", (0..keys.len()).collect()));
        }
        if let (Some(at), Some(every)) = (look, watch)
            && Instant::now() >= at
        {
            // A wiki that cannot be read now is looked at again later; the scheduled cycle reports the error.
            let changed: Vec<usize> = (0..keys.len())
                .filter(|&i| {
                    marks[i].is_some_and(|before| local::folders(config, &keys[i]).is_ok_and(|now| now != before))
                })
                .collect();
            if !changed.is_empty() {
                return Some(("watch", changed));
            }
            look = Some(Instant::now() + every);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        std::thread::sleep(left.min(CHECK));
    }
}

/// Remove transcript day folders older than `LIBRARY_TRANSCRIPT_DAYS` (default keep).
fn transcripts() -> Result<Value> {
    let retention = std::env::var("LIBRARY_TRANSCRIPT_DAYS").unwrap_or_default();
    let days = match retention.trim() {
        "" | "keep" => None,
        n => Some(
            n.parse::<u64>()
                .map_err(|_| "LIBRARY_TRANSCRIPT_DAYS must be a number of days or keep")?,
        ),
    };
    let dir = crate::rooms::transcripts_dir();
    let mut removed = vec![];
    let mut folders = 0;
    if dir.is_dir() {
        let oldest = days.map(crate::rooms::day_folder);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .map_err(|e| format!("transcripts: {e}"))?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.len() == 6 && n.chars().all(|c| c.is_ascii_digit()))
            .collect();
        names.sort();
        for name in names {
            // Day folders are YYMMDD, so string order is date order.
            if oldest.as_ref().is_some_and(|o| name < *o) {
                std::fs::remove_dir_all(dir.join(&name)).map_err(|e| format!("transcripts: {e}"))?;
                removed.push(name);
            } else {
                folders += 1;
            }
        }
    }
    Ok(json!({"retention":days.map_or(json!("keep"), |d| json!(d)),"folders":folders,"removed":removed}))
}

/// The golden file is optional. Missing means skip; a bad line is reported, not fatal.
fn golden_check(path: &Path) -> Option<Value> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => {
            let hint = format!(
                "put one JSON line per question in {}: {{\"q\": \"a real question\", \"answer_doc\": \"entities/page.md\"}}",
                path.display()
            );
            return Some(json!({"status":"not_configured","golden":path,"hint":hint}));
        }
    };
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let ok = serde_json::from_str::<Value>(line).ok().is_some_and(|v| {
            v["q"].as_str().is_some_and(|q| !q.trim().is_empty())
                && (v["answer_doc"].is_string() || v["answer_doc"].is_array())
        });
        if !ok {
            return Some(json!({"status":"invalid","golden":path,"line":i + 1}));
        }
    }
    None
}

/// One cycle. A cycle that a request or a wiki change starts (`trigger`) brings the index and vectors up to date
/// and stops there: the golden questions, the JSON index check, transcripts and backup wait for the schedule.
fn cycle(
    config: &Path,
    key: &str,
    golden: Option<&str>,
    backup_dir: Option<&str>,
    trigger: Option<&str>,
    interval: Duration,
) -> (Value, i32) {
    let mut row = json!({"library":key,"started":Utc::now().to_rfc3339_opts(SecondsFormat::Micros,false),"steps":{}});
    if let Some(trigger) = trigger {
        row["trigger"] = json!(trigger);
    }
    // A golden file the operator names (--golden or LIBRARY_GOLDEN, given by `run`) must exist; the default one is
    // optional.
    let named = golden.map(str::to_owned);
    let default_golden = crate::rooms::data_dir()
        .join("golden")
        .join(format!("{key}.jsonl"))
        .to_string_lossy()
        .into_owned();
    let golden = named.as_deref().unwrap_or(&default_golden);
    let work = (|| -> Result<i32> {
        // Originals that are not text are read first, so the index holds what is inside them.
        row["steps"]["shelf_text"] = crate::shelf_text::refresh(config, key);
        // Versions and formats of one document are grouped from the names and the text just read.
        row["steps"]["shelf_family"] = crate::shelf_family::refresh(config, key);
        row["steps"]["index"] = local::index(config, key)?;
        if trigger.is_some() {
            row["steps"]["vectors"] = crate::vectors::refresh(config, key);
            return Ok(i32::from(row["steps"]["vectors"]["status"] == "failed"));
        }
        // The JSON index of earlier releases goes once the database gives the same results.
        match crate::search_room::retire_json(config, key) {
            Ok(Some(compared)) => row["steps"]["index"]["json_index"] = compared,
            Ok(None) => {}
            Err(e) => {
                row["steps"]["index"]["json_index"] =
                    json!({"removed":false,"index_mismatch":[e]})
            }
        }
        // Vectors follow the index; a server that cannot be reached makes the cycle a warning.
        row["steps"]["vectors"] = crate::vectors::refresh(config, key);
        let vectors_failed = row["steps"]["vectors"]["status"] == "failed";
        row["steps"]["transcripts"] = transcripts()?;
        if records::enabled() {
            row["steps"]["records"] = json!({"unfiled":records::unfiled(key)?});
            // What the agents left in the rooms: code finds it, a judge chooses, an agent writes. A pick that cannot run is a
            // warning; the rest of the cycle goes on.
            row["steps"]["pick"] = crate::pick::step(config, key, interval).unwrap_or_else(|e| json!({"error": e}));
            // Upkeep work found in this library is kept as its work list. A look that cannot run is a warning.
            row["steps"]["work_list"] =
                crate::worklist::step(config, key, interval).unwrap_or_else(|e| json!({"error": e}));
        }
        let skip = if named.is_some() {
            None
        } else {
            golden_check(Path::new(golden))
        };
        let code = if let Some(status) = skip {
            row["steps"]["golden"] = status;
            1
        } else {
            let (report, code) =
                evaluation::run(config, Some(key), &["--golden".into(), golden.into()])?
                    .ok_or("configured wiki requires its policy-aware evaluator")?;
            // Preserve the scores and the questions that missed so an agent can
            // repair them. Don't duplicate a successful golden corpus on each tick.
            let misses = report["rows"]
                .as_array()
                .ok_or("incomplete evaluation report")?
                .iter()
                .filter(|r| {
                    r["rank"]
                        .as_u64()
                        .is_none_or(|v| v > report["summary"]["k"].as_u64().unwrap_or(0))
                })
                .collect::<Vec<_>>();
            row["steps"]["golden"] =
                json!({"exit":code,"golden":golden,"summary":report["summary"],"misses":misses});
            // A library with cards: the questions whose answer is not among the catalog rows an agent chooses from.
            if report["summary"].get("catalog_hit").is_some() {
                let catalog_misses: Vec<&Value> =
                    report["rows"].as_array().into_iter().flatten().filter(|r| r["catalog_rank"].is_null()).collect();
                row["steps"]["golden"]["catalog_misses"] = json!(catalog_misses);
            }
            code
        };
        // Pages near in meaning that do not link to each other, for someone to link.
        if crate::links::pages() > 0 {
            row["steps"]["links"] = crate::links::candidates(config, key, crate::links::pages())?;
        }
        if let Some(dir) = backup_dir {
            let name = Utc::now().format("%Y%m%dT%H%M%S%6fZ").to_string();
            row["steps"]["backup"] = backup::snapshot(
                config,
                Some(key),
                &Path::new(dir).join(format!("{key}-{name}.tar")),
            )?;
        }
        let pick_failed = row["steps"]["pick"].get("error").is_some();
        let list = &row["steps"]["work_list"];
        let list_failed = list.get("error").is_some() || list["command"].get("error").is_some();
        Ok(if vectors_failed || pick_failed || list_failed { code.max(1) } else { code })
    })();
    let code = match work {
        Ok(0) => {
            row["status"] = json!("ok");
            0
        }
        Ok(_) => {
            row["status"] = json!("warning");
            1
        }
        Err(error) => {
            row["status"] = json!("failed");
            row["error"] = json!(error);
            2
        }
    };
    row["ended"] = json!(Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false));
    let evidence = json!({"registry":config,"golden":golden,"backup_dir":backup_dir}).to_string();
    match records::store(
        key,
        "librarian",
        "",
        "librarian/cycle",
        &row.to_string(),
        &evidence,
    ) {
        Ok(saved) => {
            row["record_id"] = saved["id"].clone();
            (row, code)
        }
        Err(error) => {
            row["status"] = json!("failed");
            row["journal_error"] = json!(error);
            (row, 2)
        }
    }
}

pub fn run(config: &Path, key: Option<&str>, args: &[String]) -> Result<Option<i32>> {
    if !local::simple(config)?
        || args.iter().any(|v| {
            matches!(
                v.as_str(),
                "--clean" | "--reap" | "--restart" | "--dry-run" | "--dump-dir" | "--prefix"
            )
        })
    {
        return Ok(None);
    }
    let mut flags = args.to_owned();
    if let Some(i) = flags.iter().position(|v| v == "--request") {
        flags.remove(i);
        if !flags.is_empty() {
            return Err("--request takes no other librarian options".into());
        }
        // The librarian of this room takes the request within a second of its next look.
        let file = request_file();
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .map_err(|e| format!("{}: {e}", file.display()))?;
        println!("{}", json!({"requested":true}));
        return Ok(Some(0));
    }
    if let Some(i) = flags.iter().position(|v| v == "--work-list") {
        flags.remove(i);
        if !flags.is_empty() {
            return Err("--work-list takes no other librarian options".into());
        }
        // The upkeep work the librarian of this library found and has not seen done.
        let (key, _) = local::selection(config, key)?;
        println!("{}", crate::worklist::list(&key)?);
        return Ok(Some(0));
    }
    if let Some(i) = flags.iter().position(|v| v == "--work-round") {
        flags.remove(i);
        let interval: f64 = option(&mut flags, "--interval")?
            .unwrap_or_else(|| "86400".into())
            .parse()
            .map_err(|_| "invalid interval")?;
        let wait = Duration::try_from_secs_f64(interval).map_err(|_| "invalid interval")?;
        if wait.is_zero() || !flags.is_empty() {
            return Err("--work-round takes only --interval".into());
        }
        // Only the work list: look, close what is no longer found, hand open items to be fixed. A round is quick, so
        // several can run between full cycles.
        let (key, _) = local::selection(config, key)?;
        println!("{}", json!({"library": key, "work_list": crate::worklist::step(config, &key, wait)?}));
        return Ok(Some(0));
    }
    let watch = watch()?;
    let golden = option(&mut flags, "--golden")?;
    let backup_dir = option(&mut flags, "--backup-dir")?;
    let iterations: usize = option(&mut flags, "--iterations")?
        .unwrap_or_else(|| "1".into())
        .parse()
        .map_err(|_| "invalid iteration count")?;
    let interval: f64 = option(&mut flags, "--interval")?
        .unwrap_or_else(|| "86400".into())
        .parse()
        .map_err(|_| "invalid interval")?;
    let wait = Duration::try_from_secs_f64(interval).map_err(|_| "invalid interval")?;
    if iterations == 0 || wait.is_zero() || !flags.is_empty() {
        return Err(
            "expected positive iterations and interval, and recognized librarian options".into(),
        );
    }
    // Without --library the librarian keeps every library of the registry whose pages are here, one after another.
    let (keys, central) = match key {
        Some(key) => (vec![local::selection(config, Some(key))?.0], true),
        None => local::kept_here(config)?,
    };
    // A golden file the operator names holds one library's questions: the selected library's, or the central one's.
    let golden = golden.or_else(|| {
        std::env::var("LIBRARY_GOLDEN")
            .ok()
            .filter(|g| !g.trim().is_empty())
    });
    if golden.is_some() && keys.len() > 1 && !central {
        return Err("--golden and LIBRARY_GOLDEN name one library's questions: select --library".into());
    }
    let mut outcome = 0;
    let mut planned = 0;
    let mut trigger = None;
    let mut due: Vec<usize> = (0..keys.len()).collect();
    loop {
        // The cycle that starts now answers a request that is already there, and the wikis as they are now.
        requested();
        let marks: Vec<Option<[u8; 32]>> =
            keys.iter().map(|key| watch.and_then(|_| local::folders(config, key).ok())).collect();
        let mut failed = false;
        for &i in &due {
            let named = if i == 0 { golden.as_deref() } else { None };
            let (row, code) = cycle(config, &keys[i], named, backup_dir.as_deref(), trigger, wait);
            if !crate::care::inside() {
                let mut out = io::stdout().lock();
                writeln!(out, "{row}")
                    .and_then(|_| out.flush())
                    .map_err(|e| e.to_string())?;
            } else if row["steps"]["vectors"]["status"] == "partial" {
                // Inside a room nothing else asks for the documents that still wait for their vectors: the next cycle
                // comes after the rest.
                crate::care::after_rest(request);
            }
            outcome = outcome.max(code);
            failed |= code == 2;
        }
        planned += 1;
        if failed || planned >= iterations {
            break;
        }
        // A cycle that a request or a wiki change starts is extra: it does not use up one of the planned cycles.
        match rest(wait, config, &keys, watch, &marks) {
            Some((why, changed)) => {
                trigger = Some(why);
                due = changed;
                planned -= 1;
            }
            None => {
                trigger = None;
                due = (0..keys.len()).collect();
            }
        }
    }
    Ok(Some(outcome))
}
