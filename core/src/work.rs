//! A reading-room work record is an ordinary durable room observation. Notes refer
//! to its numeric ID, so two sessions can independently open and extend it.
use crate::records;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn run(args: &[String]) -> Result<(), String> {
    let (action, rest) = args
        .split_first()
        .ok_or("expected work open, note, show or list")?;
    let mut args = rest.to_vec();
    let library = crate::option(&mut args, "--library")?.unwrap_or_else(|| "main".into());
    if args.first().is_some_and(|arg| arg == "--") {
        args.remove(0);
    }
    let result = match (action.as_str(), args.as_slice()) {
        ("open", [question, initial])
            if !question.trim().is_empty() && !initial.trim().is_empty() =>
        {
            let recent = records::recall(&library, "recent_work", "")?;
            let earlier = earlier_work(&library, question)?;
            let entry = records::store(&library, "reading", question, "work/open", initial, "")?;
            json!({"work_id":entry["id"], "initial":entry, "recent_work":recent["records"],
                   "earlier_work":earlier})
        }
        ("note", [id, judgment, ..])
            if (args.len() == 2 || args.len() == 3) && !judgment.trim().is_empty() =>
        {
            let origin = open_record(&library, id)?;
            records::store(
                &library,
                "reading",
                origin["question"].as_str().ok_or("missing work question")?,
                &format!("work/{}", origin["id"]),
                judgment,
                args.get(2).map_or("", String::as_str),
            )?
        }
        // The latest ten work records with their questions, so a session finds work it does not know the ID of.
        ("list", []) => json!({"recent_work":records::recall(&library, "recent_work", "")?["records"]}),
        ("show", [id]) => {
            let origin = open_record(&library, id)?;
            let notes = records::recall(&library, "query", &format!("work/{}", origin["id"]))?;
            json!({"initial":origin, "notes":notes["records"].as_array().ok_or("invalid work notes")?.iter()
                   .filter(|note| note["room"]=="reading").collect::<Vec<_>>()})
        }
        _ => {
            return Err(
                "use work open QUESTION INITIAL, work note ID JUDGMENT [SOURCE], work show ID, or work list"
                    .into(),
            );
        }
    };
    println!("{result}");
    Ok(())
}

fn open_record(library: &str, id: &str) -> Result<Value, String> {
    let row = records::recall(library, "id", id)?;
    if row["room"] != "reading" || row["query"] != "work/open" {
        return Err("expected a reading-room work ID".into());
    }
    Ok(row)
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
