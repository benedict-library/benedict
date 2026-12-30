//! Native maintenance for a file-backed wiki and shared Rust room service.
use crate::{backup, evaluation, local, option, records};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
    sync::{Mutex, PoisonError, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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
/// removed or renamed in a wiki (the libraries whose wiki changed). `until` is when the next scheduled cycle is due; it
/// is looked at first, so requests that keep coming do not hold the scheduled cycle back.
fn rest(
    until: Instant,
    config: &Path,
    keys: &[String],
    watch: Option<Duration>,
    marks: &[Option<[u8; 32]>],
) -> Option<(&'static str, Vec<usize>)> {
    let mut look = watch.map(|w| Instant::now() + w);
    loop {
        if Instant::now() >= until {
            return None;
        }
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
        std::thread::sleep(until.saturating_duration_since(Instant::now()).min(CHECK));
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

/// Outside sources brought in: the command the operator names (`LIBRARY_INTAKE_CMD`, a command line as for
/// LIBRARY_WEB_CMD) runs with the library key and the intake folder as its last two arguments, and writes the files to
/// bring in there. The intake folder is `LIBRARY_INTAKE_DIR` (default `intake`), a folder inside the library's shelf, so
/// what the command wrote is indexed by the same cycle as `shelf:intake/...`. It is the one place of the shelf the
/// librarian writes to; a Docker installation mounts it writable for the librarian only (`setup --shelves --add-intake`).
/// It runs in the scheduled cycles, for up to `LIBRARY_INTAKE_TIMEOUT` seconds when that is set. A command that fails is a
/// failed step, the rest of the cycle goes on, and the next cycle runs it again. With `LIBRARY_INTAKE_SECONDS` it also
/// runs between the cycles (`intake_on_the_clock`); two never run at once.
fn intake(config: &Path, key: &str) -> Option<Value> {
    static ONE: Mutex<()> = Mutex::new(());
    let cmd = std::env::var("LIBRARY_INTAKE_CMD").ok().filter(|s| !s.trim().is_empty())?;
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let failed = |e: String| json!({"status":"failed","error":e});
    let run = || -> Result<Value> {
        let name = std::env::var("LIBRARY_INTAKE_DIR").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "intake".into());
        if !Path::new(&name).components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            return Err(format!("LIBRARY_INTAKE_DIR must be a folder inside the shelf: {name}"));
        }
        let shelf = local::Registry::open(config)?
            .shelf(key)?
            .ok_or("this library has no shelf to bring sources into (shelf_root or shelves)")?;
        let dir = shelf.folder(&name).ok_or_else(|| format!("no shelf named {name} to bring sources into"))?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let dir = dir.to_str().ok_or("the intake folder is not UTF-8")?.to_owned();
        let limit = crate::waits::set("LIBRARY_INTAKE_TIMEOUT")?;
        let mut step = local::Step::start("intake", &cmd, key, &dir, limit, false)?.finish(None)?;
        step["dir"] = json!(dir);
        step["status"] = json!(if step["exit_code"] == 0 { "ok" } else { "failed" });
        Ok(step)
    };
    Some(run().unwrap_or_else(failed))
}

/// Mail and news come all day, and a scheduled cycle comes once a day at the time the librarian was started. With
/// `LIBRARY_INTAKE_SECONDS` the intake also runs by itself on the multiples of that many seconds of the clock (3600: every
/// full hour), beside a cycle that is still going on, so whoever reads the files knows when they are new. It only writes
/// the files: `read` shows them at once and the next cycle indexes them. Each run is kept as a record
/// (`librarian/intake`).
fn intake_on_the_clock(config: &Path, keys: &[String], every: Duration) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    // Inside a room the librarian starts again after a failed cycle; the clock goes on.
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let (config, keys) = (config.to_owned(), keys.to_vec());
    let clock = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    std::thread::spawn(move || loop {
        let next = Duration::from_secs((clock().as_secs() / every.as_secs() + 1) * every.as_secs());
        // The clock is read again on the way: a computer that slept or set its clock still meets the full hour.
        while let Some(left) = next.checked_sub(clock()).filter(|left| !left.is_zero()) {
            std::thread::sleep(left.min(CHECK));
        }
        for key in &keys {
            let started = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
            let Some(step) = intake(&config, key) else { return };
            let row = json!({
                "library": key, "trigger": "intake", "started": started, "status": step["status"],
                "ended": Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false), "steps": {"intake": step},
            });
            let evidence = json!({"registry": config}).to_string();
            if let Err(e) = records::store(key, "librarian", "", "librarian/intake", &row.to_string(), &evidence) {
                eprintln!("{}", json!({"intake": e}));
            }
            if !crate::care::inside() {
                println!("{row}");
            } else if row["status"] == "failed" {
                eprintln!("{row}");
            }
        }
    });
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
    // The intake runs first, so what it brings is read and indexed by this cycle.
    let intake = if trigger.is_none() { intake(config, key) } else { None };
    let mut intake_failed = intake.as_ref().is_some_and(|step| step["status"] == "failed");
    if let Some(step) = intake {
        row["steps"]["intake"] = step;
    }
    // Libraries others share come up to date the same way.
    if trigger.is_none()
        && let Some((step, failed)) = crate::follow::step(config, key)
    {
        row["steps"]["follow"] = step;
        intake_failed |= failed;
    }
    let work = (|| -> Result<i32> {
        // A change seen in the wiki is a change of its pages: only they are read. The shelf waits for a cycle of its own.
        if trigger == Some("watch")
            && let Some(step) = local::index_wiki(config, key)?
        {
            row["steps"]["index"] = step;
            row["steps"]["vectors"] = crate::vectors::refresh(config, key);
            return Ok(i32::from(row["steps"]["vectors"]["status"] == "failed"));
        }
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
        Ok(if vectors_failed || pick_failed || list_failed || intake_failed { code.max(1) } else { code })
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
    if let Some(i) = flags.iter().position(|v| v == "--work-value") {
        flags.remove(i);
        if !flags.is_empty() {
            return Err("--work-value takes no other librarian options".into());
        }
        // What the open items are worth, from whoever judges them; the list and the round follow it.
        let (key, _) = local::selection(config, key)?;
        let given = std::io::read_to_string(std::io::stdin()).map_err(|e| format!("standard input: {e}"))?;
        println!("{}", crate::worklist::value(&key, &given)?);
        return Ok(Some(0));
    }
    if let Some(i) = flags.iter().position(|v| v == "--work-answer") {
        flags.remove(i);
        if !flags.is_empty() {
            return Err("--work-answer takes no other librarian options".into());
        }
        // What an agent settles of the open items; the librarian writes the pages.
        let (key, _) = local::selection(config, key)?;
        let given = std::io::read_to_string(std::io::stdin()).map_err(|e| format!("standard input: {e}"))?;
        println!("{}", crate::sorting::answer(config, &key, &given)?);
        return Ok(Some(0));
    }
    if let Some(i) = flags.iter().position(|v| v == "--work-sort") {
        flags.remove(i);
        if !flags.is_empty() {
            return Err("--work-sort takes no other librarian options".into());
        }
        // Only the sorting of the list as it stands. A look reads every document, so a caller that asks and then reads
        // the answers does not look in between.
        let (key, _) = local::selection(config, key)?;
        println!("{}", crate::sorting::only(config, &key)?);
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
    if let Some(i) = flags.iter().position(|v| v == "--pick-round") {
        flags.remove(i);
        let interval: f64 = option(&mut flags, "--interval")?
            .unwrap_or_else(|| "86400".into())
            .parse()
            .map_err(|_| "invalid interval")?;
        let wait = Duration::try_from_secs_f64(interval).map_err(|_| "invalid interval")?;
        if wait.is_zero() || !flags.is_empty() {
            return Err("--pick-round takes only --interval".into());
        }
        // Only the pick: writing up quiet workplaces takes an agent minutes, and a full cycle that waits for it leaves
        // new pages out of the index meanwhile. A schedule of its own runs it beside the librarian.
        let (key, _) = local::selection(config, key)?;
        println!("{}", json!({"library": key, "pick": crate::pick::step(config, &key, wait)?}));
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
    // A single cycle ends by itself and has nothing in between.
    if iterations > 1
        && let Some(every) = crate::waits::set("LIBRARY_INTAKE_SECONDS")?.filter(|every| !every.is_zero())
    {
        intake_on_the_clock(config, &keys, every);
    }
    let mut outcome = 0;
    let mut planned = 0;
    let mut trigger = None;
    let mut next = Instant::now();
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
        // A cycle that a request or a wiki change starts is extra: it does not use up one of the planned cycles, and it
        // does not move the time of the next one.
        if trigger.is_none() {
            next = Instant::now() + wait;
        }
        match rest(next, config, &keys, watch, &marks) {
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
