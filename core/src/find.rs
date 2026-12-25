//! `benedict find`: words across every document a question brings. A search shows a few documents; the answer often stands
//! in one it ranked lower, under words the question does not use. The questions choose the documents, each whole, and the
//! pattern finds its lines in all of them, so an agent narrows down with the next words instead of reading page by page.
use crate::{local, passage, records, redact};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

type Result<T> = std::result::Result<T, String>;

/// Documents one question brings. The DR-DCI study (arXiv 2606.14885) brings hundreds at a time; a search takes at most
/// this many (`--top` takes fewer).
const BROUGHT: usize = 100;
/// Lines shown. What is left out is counted, so the next pattern can be narrower.
const SHOWN: usize = 50;

pub fn run(args: &[String], default_config: String) -> Result<()> {
    let (mut config, mut key, mut top, mut questions, mut patterns) = (default_config, None, BROUGHT, Vec::new(), Vec::new());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().cloned().ok_or_else(|| format!("{arg} requires a value"));
        match arg.as_str() {
            "--config" => config = value()?,
            "--library" => key = Some(value()?),
            "--in" => questions.push(value()?),
            "--top" => top = value()?.parse().ok().filter(|n| (1..=BROUGHT).contains(n)).ok_or("top must be 1 to 100")?,
            _ if arg.starts_with("--") => return Err(format!("unrecognized option: {arg}")),
            _ => patterns.push(arg),
        }
    }
    let [pattern] = patterns.as_slice() else {
        return Err("find takes one PATTERN, words or a regular expression".into());
    };
    if questions.is_empty() {
        return Err("find needs --in QUESTION, once or more: the question that brings the documents to look in".into());
    }
    let wanted = regex::RegexBuilder::new(pattern).case_insensitive(true).build().map_err(|e| format!("pattern: {e}"))?;
    let registry = local::Registry::open(Path::new(&config))?;
    let key = registry.key(key.as_deref())?;
    if !registry.rows[key]["gate"].is_null() {
        return Err(format!("{key} is read through its gate, which takes search and read only"));
    }
    let mut seen = BTreeSet::new();
    let mut brought: Vec<String> = Vec::new();
    for question in &questions {
        let found = local::search_in(&registry, key, question, top, local::near_wait()?, false, None)?;
        for hit in found["hits"].as_array().into_iter().flatten() {
            let path = hit["original"].as_str().or_else(|| hit["path"].as_str()).unwrap_or("");
            if seen.insert(path.to_owned()) {
                brought.push(path.to_owned());
            }
        }
    }
    // A document deleted since the index is not there to look into.
    let (mut lines, mut left, mut holding) = (Vec::new(), 0, Vec::new());
    for path in &brought {
        let Ok(page) = local::read(&registry, key, path, None) else { continue };
        let mut holds = false;
        for (at, line) in page["text"].as_str().unwrap_or("").lines().enumerate().filter(|(_, l)| wanted.is_match(l)) {
            holds = true;
            if lines.len() < SHOWN {
                lines.push(json!({"path":path, "line":at + 1, "text":passage::shown(pattern, line)}));
            } else {
                left += 1;
            }
        }
        if holds {
            holding.push(json!({"library":key, "path":path}));
        }
    }
    let mut output: Value = json!({"library":key, "documents":brought.len(), "holding":holding.len(), "lines":lines, "left":left});
    redact::value(&mut output);
    if records::enabled() {
        let sources = serde_json::to_string(&holding).map_err(|e| e.to_string())?;
        output["record_id"] = records::store(key, "search", &questions.join("\n"), pattern, "", &sources)?["id"].clone();
    }
    crate::out::line(&output);
    Ok(())
}

