//! What the library holds, as one text that stays the same from session to session until a document changes. An agent's
//! program puts it at the start of a conversation, and the model's provider then reuses its reading of it for every
//! later request (cache-augmented generation, arXiv 2412.15605: the same beginning, to the letter). A library that fits
//! is there whole; a larger one is there as its list of documents, and the search brings the rest.
use crate::{index_store, local, redact};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

type Result<T> = std::result::Result<T, String>;

/// Claude Code shows a hook's text up to this many characters; a longer one becomes a file nobody is asked to read.
pub(crate) const LIMIT: usize = 10_000;

/// The bundle in at most `limit` characters; None for a library without documents.
pub(crate) fn text(registry: &local::Registry, key: &str, limit: usize, ko: bool) -> Result<Option<String>> {
    let name = registry.rows[key]["name"].as_str().unwrap_or(key);
    // The parts of a long document are indexed beside it; the document stands for them.
    let titles: BTreeMap<String, String> =
        index_store::titles(key)?.into_iter().filter(|(path, _)| crate::passage::parse(path).is_none()).collect();
    if titles.is_empty() {
        return Ok(None);
    }
    let head = match ko {
        true => format!("{name}의 글 {}개 전문이다.\n", titles.len()),
        false => format!("All {} documents of {name}, whole.\n", titles.len()),
    };
    if let Some(whole) = whole(registry, key, &titles, limit.saturating_sub(head.chars().count())) {
        return Ok(Some(masked(head + whole.as_str())));
    }
    let head = match ko {
        true => format!("{name}에 있는 글 {}개의 목록이다. 원문은 benedict read 경로로 연다.\n", titles.len()),
        false => format!("The {} documents of {name}. benedict read PATH opens one.\n", titles.len()),
    };
    let left = limit.saturating_sub(head.chars().count());
    let list = [titled(&titles), named(&titles)].into_iter().find(|list| list.chars().count() <= left);
    Ok(Some(masked(head + list.unwrap_or_else(|| counted(&titles, left, ko)).as_str())))
}

fn masked(text: String) -> String {
    let mut value = Value::String(text);
    redact::value(&mut value);
    value.as_str().unwrap_or("").to_owned()
}

/// Every document's text, when all of them fit. Reading stops at the first that does not.
fn whole(registry: &local::Registry, key: &str, titles: &BTreeMap<String, String>, limit: usize) -> Option<String> {
    let (mut out, mut size) = (String::new(), 0);
    for path in titles.keys() {
        let page = local::read(registry, key, path, None).ok()?;
        let part = format!("\n<<< {path}\n{}\n", page["text"].as_str()?.trim());
        size += part.chars().count();
        if size > limit {
            return None;
        }
        out += &part;
    }
    Some(out)
}

/// One line a document: its path, and its title when that says more than the path.
fn titled(titles: &BTreeMap<String, String>) -> String {
    titles.iter().map(|(path, title)| if path == title { format!("{path}\n") } else { format!("{path} — {title}\n") }).collect()
}

fn folders(titles: &BTreeMap<String, String>) -> BTreeMap<&str, Vec<&str>> {
    let mut folders: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for path in titles.keys() {
        let at = path.rfind('/').or_else(|| path.find(':')).map_or(0, |at| at + 1);
        folders.entry(&path[..at]).or_default().push(&path[at..]);
    }
    folders
}

/// One line a folder, with the names of its documents.
fn named(titles: &BTreeMap<String, String>) -> String {
    folders(titles).into_iter().map(|(folder, names)| format!("{folder} {}\n", names.join(", "))).collect()
}

/// One line a folder, with how many documents it holds: the fullest folders, as many as fit.
fn counted(titles: &BTreeMap<String, String>, limit: usize, ko: bool) -> String {
    let mut rows: Vec<(usize, &str)> = folders(titles).into_iter().map(|(folder, names)| (names.len(), folder)).collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    let (mut out, mut size) = (String::new(), 0);
    for (count, folder) in rows {
        let line = if ko { format!("{folder} 글 {count}개\n") } else { format!("{folder} {count} documents\n") };
        size += line.chars().count();
        if size > limit {
            break;
        }
        out += &line;
    }
    out
}

/// `benedict bundle`: the same text for a program that takes the start of its conversation from a file.
pub fn run(args: &[String], default_config: String) -> Result<()> {
    let options = crate::records::options(args, &["config", "library", "chars"])?;
    let limit = match options.get("chars") {
        Some(n) => n.parse().ok().filter(|n| *n > 0).ok_or("chars must be a number")?,
        None => LIMIT,
    };
    let config = options.get("config").map_or(default_config, |c| (*c).to_owned());
    let registry = local::Registry::open(Path::new(&config))?;
    let key = registry.key(options.get("library").copied())?;
    crate::out::print(&text(&registry, key, limit, local::korean())?.unwrap_or_default());
    Ok(())
}

