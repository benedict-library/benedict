//! Who does an item of the work list. The librarian asks its sorter whether code or a judge settles the item or an
//! agent has to work on it. What is settled the librarian writes into the page itself, and it keeps the answer, the
//! reason and the lines as they were. Only what is left for an agent is handed out.
use crate::{files, local, pick, records, worklist};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;

/// What the librarian keeps of who does an item.
const HANDS: &str = "librarian/work-hand";
const KEPT: &str = "work-list:hand";
pub(crate) const AGENT: &str = "agent";
const HOW: &str = "Say who settles this item. code: a rule settles it without judgement. judge: choosing among given \
answers settles it. agent: someone has to read and write. Answer with one JSON line {\"hand\", \"why\"}. For a \
broken_link that code or the judge settles add \"replace\": [{\"word\": a missing name, \"page\": the path of the page it \
means, or null to keep the words without the brackets}]. A missing name you leave out goes to an agent. A new_source is \
settled by code or the judge when nothing in it has to be written, such as a copy of another original; one that belongs \
in a page goes to an agent.";

/// How many items are sorted in one cycle. Unset or 0: nothing is sorted and every item is handed out.
pub(crate) fn limit() -> Result<usize> {
    match pick::setting("LIBRARY_SORT_LIMIT")? {
        Some(v) => v.trim().parse().map_err(|_| "LIBRARY_SORT_LIMIT must be a whole number".into()),
        None => Ok(0),
    }
}

/// What is kept of each item, by its title: the latest answer.
pub(crate) fn hands(key: &str) -> Result<BTreeMap<String, Value>> {
    let mut kept = BTreeMap::new();
    for row in records::in_librarian_room(key, HANDS)? {
        let body: Value = serde_json::from_str(row["answer"].as_str().unwrap_or_default())
            .map_err(|e| format!("work-hand record {}: {e}", row["id"]))?;
        kept.insert(row["question"].as_str().unwrap_or_default().to_owned(), body);
    }
    Ok(kept)
}

/// The kept answer when it still speaks of the item as it is now: the item it was given for, or the same item with
/// only the names that were left for an agent.
pub(crate) fn hand<'a>(kept: Option<&'a Value>, item: &Value) -> Option<&'a Value> {
    kept.filter(|k| k["item"] == item["id"] || (k["left"].is_array() && k["left"] == item["detail"]["missing"]))
}

/// Whether it was said of an original, as its text is now, that nothing has to be written.
pub(crate) fn settled(kept: Option<&Value>, detail: &Value) -> bool {
    kept.is_some_and(|k| k["settled"] == true && k["text"] == detail["text"])
}

/// One sorting without a look at the library.
pub(crate) fn only(config: &Path, key: &str) -> Result<Value> {
    match limit()? {
        0 => Err("--work-sort needs LIBRARY_SORT_LIMIT above 0".into()),
        n => Ok(json!({"library": key, "sort": step(config, key, Duration::from_secs(86400), n)?})),
    }
}

/// Asks about the first items that have no answer yet, in the order of the list.
pub(crate) fn step(config: &Path, key: &str, interval: Duration, limit: usize) -> Result<Value> {
    let command = pick::setting("LIBRARY_SORT_COMMAND")?;
    let courier = pick::setting("LIBRARY_PICK_COURIER")?.is_some_and(|v| v.trim() == "1");
    let ask = match (&command, courier) {
        (Some(command), _) => pick::Ask::Command(command, pick::cap(interval)?),
        (None, true) => pick::Ask::Courier,
        (None, false) => return Ok(json!({"reason": "no LIBRARY_SORT_COMMAND"})),
    };
    let (_, wiki) = local::selection(config, Some(key))?;
    let mut count: BTreeMap<String, u64> = BTreeMap::new();
    let (mut waiting, mut failed) = (Vec::new(), Vec::new());
    let list = worklist::list(key)?;
    let unsorted = list["items"].as_array().into_iter().flatten().filter(|item| item["hand"].is_null());
    for item in unsorted.take(limit) {
        let input = json!({"task": "sort a work-list item", "library": key, "wiki": wiki, "item": item, "how": HOW,
            "hands": {"code": "a rule settles it", "judge": "choosing among given answers settles it", "agent": "someone has to read and write"}});
        match ask.ask(key, &format!("sort item {}", item["id"]), &input)? {
            pick::Answer::Waiting => waiting.push(item["id"].clone()),
            pick::Answer::Failed(error) => failed.push(json!({"id": item["id"], "error": error})),
            pick::Answer::Ready(reply) => {
                let body = settle(&wiki, key, item, &reply)?;
                *count.entry(body["hand"].as_str().unwrap_or(AGENT).to_owned()).or_default() += 1;
            }
        }
    }
    Ok(json!({"hands": count, "waiting": waiting, "failed": failed}))
}

/// Keeps one answer and writes what it settles. An answer that cannot be used changes no page and leaves the item for
/// an agent, with the reason. The answer is kept before the page is written, so the lines as they were are never lost.
fn settle(wiki: &Path, key: &str, item: &Value, reply: &Value) -> Result<Value> {
    let missing: Vec<&str> = item["detail"]["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let (body, page) = match read(wiki, item, &missing, reply) {
        Ok(read) => read,
        Err(why) => (json!({"hand": AGENT, "why": format!("the sorter's answer could not be used: {why}"), "left": missing}), None),
    };
    keep(wiki, key, item, body, page)
}

/// Keeps an answer in the room, then writes the page.
fn keep(wiki: &Path, key: &str, item: &Value, mut body: Value, page: Page) -> Result<Value> {
    body["item"] = item["id"].clone();
    let title = format!("{} {}", item["kind"].as_str().unwrap_or_default(), item["target"].as_str().unwrap_or_default());
    records::store(key, "librarian", &title, HANDS, &body.to_string(), KEPT)?;
    if let Some((path, text)) = page {
        files::wiki_page(&path, text.as_bytes(), wiki)?;
    }
    Ok(body)
}

/// Settles open items with what an agent answers: {"items": [{"id", "why", "replace"}]}, `replace` as a sorter gives it.
/// The agent answers in the library it works for and the librarian writes the page, so an answer that names no page of
/// the wiki, or a name that is not missing, changes nothing and is told back.
pub(crate) fn answer(config: &Path, key: &str, given: &str) -> Result<Value> {
    let given: Value = serde_json::from_str(given).map_err(|e| format!("--work-answer reads JSON on standard input: {e}"))?;
    let rows = given["items"].as_array().ok_or("--work-answer needs an items list")?;
    let (_, wiki) = local::selection(config, Some(key))?;
    let list = worklist::list(key)?;
    let (mut settled, mut refused) = (Vec::new(), Vec::new());
    for row in rows {
        let item = list["items"].as_array().into_iter().flatten().find(|item| item["id"] == row["id"]);
        let done = item.ok_or_else(|| "no open item has this id".to_owned()).and_then(|item| {
            if item["kind"] == worklist::NEW_SOURCE {
                if row["why"].as_str().is_none_or(|why| why.trim().is_empty()) {
                    return Err("say why nothing in it has to be written; an original that belongs in a page closes when the page names it".into());
                }
                return keep(&wiki, key, item, json!({"hand": AGENT, "why": row["why"], "settled": true, "text": item["detail"]["text"]}), None);
            }
            let missing: Vec<&str> = item["detail"]["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let given = json!({"hand": AGENT, "why": row["why"], "replace": row["replace"]});
            match read(&wiki, item, &missing, &given)? {
                (body, Some(page)) => keep(&wiki, key, item, body, Some(page)),
                _ => Err("the answer settles nothing in it".into()),
            }
        });
        match done {
            Ok(body) => settled.push(json!({"id": row["id"], "left": body["left"], "lines": body["lines"]})),
            Err(error) => refused.push(json!({"id": row["id"], "error": error})),
        }
    }
    Ok(json!({"library": key, "settled": settled, "refused": refused}))
}

type Page = Option<(PathBuf, String)>;

/// What to keep of an answer, and the page as it will be when the answer settles something.
fn read(wiki: &Path, item: &Value, missing: &[&str], reply: &Value) -> Result<(Value, Page)> {
    let hand = reply["hand"].as_str().unwrap_or_default();
    if !["code", "judge", AGENT].contains(&hand) {
        return Err(format!("the hand is code, judge or agent, not {hand:?}"));
    }
    let why = &reply["why"];
    if item["kind"] == worklist::NEW_SOURCE {
        return Ok((json!({"hand": hand, "why": why, "settled": hand != AGENT, "text": item["detail"]["text"]}), None));
    }
    let mut picks = BTreeMap::new();
    for row in reply["replace"].as_array().into_iter().flatten() {
        let word = row["word"].as_str().filter(|w| missing.contains(w)).ok_or_else(|| format!("not a missing name: {}", row["word"]))?;
        let page = match &row["page"] {
            Value::Null => None,
            Value::String(page) => Some(inside(wiki, page).map(|_| page.clone())?),
            other => return Err(format!("a page is a path or null: {other}")),
        };
        picks.insert(word.to_owned(), page);
    }
    let left: Vec<&str> = missing.iter().filter(|w| !picks.contains_key(**w)).copied().collect();
    if picks.is_empty() {
        if hand != AGENT {
            return Err(format!("{hand} settles nothing in it"));
        }
        return Ok((json!({"hand": AGENT, "why": why, "left": left}), None));
    }
    let path = inside(wiki, item["target"].as_str().unwrap_or_default())?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("read the page: {e}"))?;
    let (new, lines) = relink(&text, &picks);
    if lines.is_empty() {
        return Err("the page no longer has these names".into());
    }
    let hand = if left.is_empty() { hand } else { AGENT };
    Ok((json!({"hand": hand, "why": why, "left": left, "replace": reply["replace"], "lines": lines}), Some((path, new))))
}

/// A page of the wiki that is there, by its path inside the wiki.
fn inside(wiki: &Path, page: &str) -> Result<PathBuf> {
    let path = Path::new(page);
    if !page.ends_with(".md") || !path.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("not a page of the wiki: {page:?}"));
    }
    let full = wiki.join(path);
    let real = full.canonicalize().map_err(|_| format!("no such page: {page:?}"))?;
    let root = wiki.canonicalize().map_err(|e| e.to_string())?;
    if real.starts_with(root) && real.is_file() { Ok(full) } else { Err(format!("not a page of the wiki: {page:?}")) }
}

/// The text with each picked name pointed at its page, or kept as plain words, and the changed lines before and after.
/// Code, fenced or in a span, stays as it is.
pub(crate) fn relink(text: &str, picks: &BTreeMap<String, Option<String>>) -> (String, Vec<[String; 2]>) {
    let (mut out, mut lines, mut fenced) = (String::with_capacity(text.len()), Vec::new(), false);
    for line in text.split_inclusive('\n') {
        let fence = line.trim_start().starts_with("\u{60}\u{60}\u{60}");
        let new = if fenced || fence { line.to_owned() } else { relink_line(line, picks) };
        fenced ^= fence;
        if new != line {
            lines.push([line.trim_end().to_owned(), new.trim_end().to_owned()]);
        }
        out.push_str(&new);
    }
    (out, lines)
}

fn relink_line(line: &str, picks: &BTreeMap<String, Option<String>>) -> String {
    let bar = if line.trim_start().starts_with('|') { "\\|" } else { "|" };
    let mut out = String::with_capacity(line.len());
    for (i, piece) in line.split('\u{60}').enumerate() {
        if i > 0 {
            out.push('\u{60}');
        }
        // Every second piece between backticks is a code span.
        if i % 2 == 1 {
            out.push_str(piece);
            continue;
        }
        let mut rest = piece;
        while let Some((start, inner, after)) = worklist::next_link(rest) {
            let name = inner.split(['|', '#']).next().unwrap_or_default().trim().trim_end_matches('\\').trim_end();
            let shown = inner.split_once('|').map_or(name, |(_, label)| label.trim());
            out.push_str(&rest[..start]);
            match picks.get(name) {
                Some(Some(page)) => out.push_str(&format!("[[{}{bar}{shown}]]", page.strip_suffix(".md").unwrap_or(page))),
                Some(None) => out.push_str(shown),
                None => out.push_str(&rest[start..after]),
            }
            rest = &rest[after..];
        }
        out.push_str(rest);
    }
    out
}
