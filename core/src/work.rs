//! A reading-room work record is an ordinary durable room observation. Notes refer
//! to its numeric ID, so two sessions can independently open and extend it.
use crate::records;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn run(args: &[String]) -> Result<(), String> {
    let (action, rest) = args
        .split_first()
        .ok_or("expected work open, note, condition, show or list")?;
    let mut args = rest.to_vec();
    let library = crate::option(&mut args, "--library")?.unwrap_or_else(records::default_library);
    let named = crate::option(&mut args, "--session")?.or_else(session).unwrap_or_default();
    let work = if action == "ran" { crate::option(&mut args, "--work")? } else { None };
    if args.first().is_some_and(|arg| arg == "--") {
        args.remove(0);
    }
    if let Some(reply) = at_gate(&library, action, &args)? {
        println!("{reply}");
        return Ok(());
    }
    let result = match (action.as_str(), args.as_slice()) {
        ("open", [question, initial])
            if !question.trim().is_empty() && !initial.trim().is_empty() =>
        {
            let recent = records::recall(&library, "recent_work", "")?;
            let earlier = earlier_work(&library, question)?;
            // The work a session opens is where its later searches and reads are kept.
            let entry = records::store_with(&library, "reading", question, "work/open", initial, "", &of(&named))?;
            json!({"work_id":entry["id"], "initial":entry, "recent_work":recent["records"],
                   "earlier_work":earlier})
        }
        // A note keeps the session that wrote it, so a judgment left on another session's work is told apart.
        ("note", [id, judgment, ..])
            if (args.len() == 2 || args.len() == 3) && !judgment.trim().is_empty() =>
        {
            let origin = open_record(&library, id)?;
            let source = args.get(2).map_or("", String::as_str);
            records::store_with(
                &library,
                "reading",
                origin["question"].as_str().ok_or("missing work question")?,
                &format!("work/{}", origin["id"]),
                &with_source(judgment, source),
                source,
                &of(&named),
            )?
        }
        ("condition", [id, condition, choice @ ..]) if !condition.trim().is_empty() => {
            add_condition(&library, id, condition, choice)?
        }
        // One run the courier hands over: kept on the work --work names, else on the session's work.
        ("ran", [why, command, code, file, shown]) if !why.trim().is_empty() && !command.trim().is_empty() => {
            let did = ran_note(why, command, code, shown);
            let session = (!named.is_empty()).then_some(named.as_str());
            json!({"work": pile(&library, work.as_deref(), session, why, &did, file)?})
        }
        // The latest ten work records with their questions, so a session finds work it does not know the ID of.
        ("list", []) => json!({"recent_work":records::recall(&library, "recent_work", "")?["records"]}),
        // Opening a work is kept apart from its notes, with the session that opened it: activity then shows which
        // session went on from which work.
        ("show", [id]) => {
            let origin = open_record(&library, id)?;
            let question = origin["question"].as_str().ok_or("missing work question")?;
            let work_id = origin["id"].to_string();
            records::store_with(&library, "reading", question, &format!("work/{work_id}/shown"), &format!("show work {work_id}"),
                &work_id, &of(&named))?;
            let notes = records::recall(&library, "query", &format!("work/{}", origin["id"]))?;
            json!({"initial":origin, "notes":notes["records"].as_array().ok_or("invalid work notes")?.iter()
                   .filter(|note| note["room"]=="reading").collect::<Vec<_>>(),
                   "conditions":conditions(&library, &origin)?})
        }
        _ => {
            return Err(
                "use work open QUESTION INITIAL, work note ID JUDGMENT [SOURCE], work condition ID CONDITION [--quote WORDS [--source PATH|RECORD_ID] | --ask QUESTION | --drop REASON], work ran [--work ID] REASON COMMAND EXIT_CODE OUTPUT_FILE SHOWN, work show ID, or work list"
                    .into(),
            );
        }
    };
    println!("{result}");
    Ok(())
}

/// A judgment whose source is a file on this machine keeps the file's head and tail beside it, so a later session
/// reads the evidence in the reading room, not only a path it may not reach. Other sources stay as given.
fn with_source(judgment: &str, source: &str) -> String {
    // A caller at the gate names no file of this computer.
    if std::env::var_os(crate::gate::THROUGH_GATE).is_some() {
        return judgment.to_string();
    }
    const HEAD: usize = 40;
    const TAIL: usize = 20;
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    let path = std::path::Path::new(source);
    let fits = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES);
    let Some(text) = fits.then(|| std::fs::read(path).ok()).flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
    else {
        return judgment.to_string();
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut note = format!("{judgment}\n--- {source} ---\n");
    if lines.len() <= HEAD + TAIL {
        note.push_str(&lines.join("\n"));
    } else {
        note.push_str(&lines[..HEAD].join("\n"));
        note.push_str(&format!("\n… {} lines left out …\n", lines.len() - HEAD - TAIL));
        note.push_str(&lines[lines.len() - TAIL..].join("\n"));
    }
    note
}

/// One courier run as a work note: what ran and why, how it ended, and the head of what it showed. The whole output
/// stays in the run file the note names as its source.
fn ran_note(why: &str, command: &str, code: &str, shown: &str) -> String {
    const SHOWN_CHARS: usize = 1500;
    let mut note = format!("ran (exit {code}): {command}\nwhy: {why}");
    let head: String = shown.chars().take(SHOWN_CHARS).collect();
    if !head.trim().is_empty() {
        note.push('\n');
        note.push_str(head.trim_end());
    }
    let more = shown.chars().count().saturating_sub(SHOWN_CHARS);
    if more > 0 {
        note.push_str(&format!("\n… [+{more} chars in the file]"));
    }
    note
}

/// A library reached through its gate keeps its works there: the work goes to that gate and its answer comes
/// back as it is. None for a library here, and always inside a command the gate runs.
fn at_gate(library: &str, action: &str, args: &[String]) -> Result<Option<Value>, String> {
    if !behind_gate(library) {
        return Ok(None);
    }
    let mut sent = vec![action.to_owned()];
    sent.extend_from_slice(args);
    to_gate(library, "work", sent).map(Some)
}

/// Whether `library` is reached through its gate from here; never inside a command the gate runs.
pub(crate) fn behind_gate(library: &str) -> bool {
    if std::env::var_os(crate::gate::THROUGH_GATE).is_some() {
        return false;
    }
    let config = gate_config();
    config.is_file() && crate::local::send_at_gate_known(&config, library).unwrap_or(false)
}

/// One command sent to that library's gate; the gate's refusal comes back as this command's error.
pub(crate) fn to_gate(library: &str, cmd: &str, args: Vec<String>) -> Result<Value, String> {
    let reply = crate::local::send_at_gate(&gate_config(), library, cmd, args)?.ok_or("the gate gave no answer")?;
    match reply["error"].as_str() {
        Some(e) => Err(e.to_owned()),
        None => Ok(reply),
    }
}

fn gate_config() -> std::path::PathBuf {
    std::env::var("LIBRARY_CONFIG").unwrap_or_else(|_| "library.json".into()).into()
}

/// The session a command belongs to: LIBRARY_SESSION, the name the caller's program gives one conversation.
pub(crate) fn session() -> Option<String> {
    std::env::var("LIBRARY_SESSION").ok().filter(|s| !s.trim().is_empty())
}

fn of(session: &str) -> records::Extra<'_> {
    records::Extra { session, turns: "", kind: "event" }
}

/// Keep on a work what a search or a read did: on the work `--work` names, else on the session's work. That is the
/// work the session opened last; a session without one gets it now, under the words it asked. The result names the
/// work and says whether this call opened it. Without a work and a session nothing is kept.
pub(crate) fn pile(
    library: &str,
    work: Option<&str>,
    session: Option<&str>,
    asked: &str,
    did: &str,
    source: &str,
) -> Result<Option<Value>, String> {
    let (origin, opened) = match (work, session) {
        (Some(id), _) => (open_record(library, id).map_err(|e| format!("--work {id}: {e}"))?, false),
        (None, Some(session)) => {
            let rows = records::recall(library, "session", session)?;
            let last = rows["records"]
                .as_array()
                .ok_or("invalid session records")?
                .iter()
                .rev()
                .find(|row| row["room"] == "reading" && row["query"] == "work/open");
            match last {
                Some(row) => (row.clone(), false),
                None => {
                    let initial = format!("Opened by the first search or read of session {session}");
                    (records::store_with(library, "reading", asked, "work/open", &initial, "", &of(session))?, true)
                }
            }
        }
        (None, None) => return Ok(None),
    };
    let question = origin["question"].as_str().ok_or("missing work question")?;
    records::store_with(library, "reading", question, &format!("work/{}", origin["id"]), did, source, &of(session.unwrap_or("")))?;
    Ok(Some(json!({"id":origin["id"], "opened":opened})))
}

fn open_record(library: &str, id: &str) -> Result<Value, String> {
    let row = records::recall(library, "id", id)?;
    if row["room"] != "reading" || row["query"] != "work/open" {
        return Err("expected a reading-room work ID".into());
    }
    Ok(row)
}

/// One condition of the work (a rule, number, default or approval step) and what carries it: words of the task, words
/// of a page this work read or of a kept record, the question to ask, or nothing yet. The words must be there as
/// written, spacing aside; whether they support the condition is for its reader to judge. A condition written again
/// replaces its earlier choice.
fn add_condition(library: &str, id: &str, condition: &str, choice: &[String]) -> Result<Value, String> {
    let origin = open_record(library, id)?;
    let choice = records::options(choice, &["quote", "source", "ask", "drop"])?;
    let (state, words, source) = match (choice.get("quote"), choice.get("ask"), choice.get("drop"), choice.get("source")) {
        (Some(words), None, None, None) => {
            if !has_words(&origin["question"], words) {
                return Err(format!(
                    "these words are not in the task: {words}; quote the task, name the --source they come from, or --ask"
                ));
            }
            ("based", *words, "task")
        }
        (Some(words), None, None, Some(source)) => {
            if !source_texts(library, &origin, source)?.iter().any(|text| has_words(text, words)) {
                return Err(format!("these words are not in {source}: {words}"));
            }
            ("based", *words, *source)
        }
        (None, Some(question), None, None) => ("to_ask", *question, ""),
        (None, None, Some(reason), None) => ("dropped", *reason, ""),
        (None, None, None, None) => ("unbased", "", ""),
        _ => return Err("a condition has one of --quote WORDS (with --source), --ask QUESTION and --drop REASON".into()),
    };
    let kept = json!({"state":state, "words":words}).to_string();
    let row = records::store(library, "reading", condition, &format!("work/{}/condition", origin["id"]), &kept, source)?;
    let mut out = json!({"id":row["id"], "work_id":origin["id"], "condition":condition, "state":state, "words":words, "source":source});
    if state == "to_ask" {
        // An answer the operator already gave is not asked for again.
        out["asked_before"] = Value::Array(records::asked(library, words, condition, 3)?);
    }
    Ok(out)
}

fn has_words(text: &Value, words: &str) -> bool {
    let plain = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    plain(text.as_str().unwrap_or("")).contains(&plain(words))
}

/// What a source says: the answer of a kept record by its ID, or a page as this work read it. A page read before the
/// work began may have changed since, so it is read again.
fn source_texts(library: &str, origin: &Value, source: &str) -> Result<Vec<Value>, String> {
    if source.parse::<i64>().is_ok() {
        let mut row = records::recall(library, "id", source)?;
        if row["kind"] != "record" && !(row["room"] == "reading" && row["query"] == "") {
            return Err(format!("record {source} is neither a saved answer nor a page that was read; an agent's own note carries no condition"));
        }
        return Ok(vec![row["answer"].take()]);
    }
    let rows = records::recall(library, "source", source)?;
    let read: Vec<Value> = rows["records"]
        .as_array()
        .ok_or("invalid read records")?
        .iter()
        .filter(|row| row["room"] == "reading" && row["query"] == "" && row["id"].as_i64() > origin["id"].as_i64())
        .map(|row| row["answer"].clone())
        .collect();
    if read.is_empty() {
        return Err(format!("this work has not read {source} in the library {library}; run benedict read {source} first"));
    }
    Ok(read)
}

/// The conditions of a work record by what carries them. `open` counts those without words yet.
fn conditions(library: &str, origin: &Value) -> Result<Value, String> {
    let rows = records::recall(library, "query", &format!("work/{}/condition", origin["id"]))?;
    let mut latest: Vec<Value> = Vec::new();
    for row in rows["records"].as_array().ok_or("invalid work conditions")? {
        let kept: Value = serde_json::from_str(row["answer"].as_str().unwrap_or("")).map_err(|e| e.to_string())?;
        latest.retain(|c| c["condition"] != row["question"]);
        latest.push(json!({"id":row["id"], "condition":row["question"], "state":kept["state"], "words":kept["words"],
            "source":row["source"], "agent":row["agent"]}));
    }
    let of = |state: &str| latest.iter().filter(|c| c["state"] == state).cloned().collect::<Vec<_>>();
    let (unbased, to_ask) = (of("unbased"), of("to_ask"));
    Ok(json!({"open":unbased.len() + to_ask.len(), "based":of("based"), "unbased":unbased, "to_ask":to_ask, "dropped":of("dropped")}))
}

/// Earlier work on the same task, with the judgments and sources noted on it, so a restarted
/// task begins from the corrections and observations of the previous attempts rather than only
/// from its title. The same question (ignoring spacing and case) comes first, then work whose
/// question shares at least two words with this one; newest first within each, at most three.
fn earlier_work(library: &str, question: &str) -> Result<Vec<Value>, String> {
    const LIMIT: usize = 3;
    const NOTE_CHARS: usize = 300;
    let same = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let key = same(question);
    let mine: BTreeSet<String> = crate::local::words(question).collect();
    let need = mine.len().min(2);
    let opened = records::recall(library, "query", "work/open")?;
    let mut found: Vec<(bool, Value)> = opened["records"]
        .as_array()
        .ok_or("invalid work records")?
        .iter()
        .rev()
        .filter(|row| row["room"] == "reading")
        .filter_map(|row| {
            let theirs = row["question"].as_str().unwrap_or("");
            let is_same = !key.is_empty() && same(theirs) == key;
            let shared = crate::local::words(theirs).filter(|w| mine.contains(w)).collect::<BTreeSet<_>>().len();
            (is_same || (need > 0 && shared >= need)).then(|| (is_same, row.clone()))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let clip = |text: &Value| text.as_str().unwrap_or("").chars().take(NOTE_CHARS).collect::<String>();
    let mut out = Vec::new();
    for (is_same, row) in found.into_iter().take(LIMIT) {
        let notes = records::recall(library, "query", &format!("work/{}", row["id"]))?;
        let notes: Vec<Value> = notes["records"]
            .as_array()
            .ok_or("invalid work notes")?
            .iter()
            .filter(|note| note["room"] == "reading")
            .map(|note| json!({"id":note["id"],"answer":clip(&note["answer"]),"source":note["source"],"at":note["at"]}))
            .collect();
        out.push(json!({"id":row["id"],"question":row["question"],"initial":clip(&row["answer"]),
            "at":row["at"],"same":is_same,"notes":notes}));
    }
    Ok(out)
}
