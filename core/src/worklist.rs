//! The librarian's work list. Upkeep work the library needs is found by code in each scheduled cycle and kept in the
//! librarian room of the library it belongs to: a wiki link that names no document, several pages under one title,
//! and whatever the operator's check command reports. An item is one record when it is found and one when it is no
//! longer found, so the room holds the list as it is now and its history.
use crate::{links, local, passage, pick, records, shelf, sorting};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;

/// What the records of the list carry: the query names the list, the source says what became of the item.
const QUERY: &str = "librarian/work-list";
const OPEN: &str = "work-list:open";
const DONE: &str = "work-list:done";
/// What the librarian keeps when it hands an item to be fixed.
const FIXES: &str = "librarian/work-fix";
/// What an item is worth: the order the items are listed and handed in.
const VALUES: &str = "librarian/work-value";
const VALUED: &str = "work-list:value";
/// Open items handed to be fixed in one cycle, unless LIBRARY_WORK_LIMIT says otherwise.
// 근거: one agent task took about 161 seconds in a measured run; one a cycle keeps a cycle within minutes.
const FIX_LIMIT: usize = 1;
/// An item handed and still open is handed again after this many intervals between cycles.
const RETRY_CYCLES: u32 = 3;
/// What whoever takes an item is asked to do.
const HOW_FIX: &str = "Change the pages of the wiki so the librarian no longer finds this item. broken_link: point each \
missing [[link]] at the document it means (by its path, file name or title) or, when no document is meant, keep the \
words without the brackets. same_title: keep one page under the title and give the others their own titles, or merge \
them; a page's title is its first `# ` heading, and the title of its front matter only when it has none, so change both. \
new_source: read the original and write what it says into the wiki. Look first for the page about the same thing and add to \
it; write a page only when there is none. Write nothing the original does not say, and name the original in the page's `sources`. \
When nothing in it is worth a page, settle it with `librarian --work-answer` and say why. \
Another kind: do what its detail asks. The next look of the librarian checks the change and closes the item.";
/// The kinds code finds. The check command reports the other kinds.
const BROKEN_LINK: &str = "broken_link";
const SAME_TITLE: &str = "same_title";
/// An original on the shelf that no page of knowledge names as its source.
pub(crate) const NEW_SOURCE: &str = "new_source";

struct Item {
    kind: String,
    target: String,
    detail: Value,
    by: &'static str,
}

impl Item {
    /// What names the item in the room: its kind and what it is about.
    fn title(&self) -> String {
        format!("{} {}", self.kind, self.target)
    }
}

/// One look at library key. What is found now is compared with the open items: a new find opens an item, an open item
/// found with other details is kept again with what is found now, and an open item that is no longer found is closed. An item the check command reported is closed only by a run of that command
/// that answered, so a command that failed or is not set closes nothing.
pub fn step(config: &Path, key: &str, interval: Duration) -> Result<Value> {
    let mut found = BTreeMap::new();
    let limit = source_limit()?;
    let (items, sources) = by_code(config, key, limit > 0)?;
    for item in items {
        found.insert(item.title(), item);
    }
    let mut out = json!({});
    let mut answered = false;
    if let Some(command) = pick::setting("LIBRARY_CHECK_COMMAND")? {
        match by_command(&command, config, key, pick::cap(interval)?) {
            Ok(items) => {
                answered = true;
                for item in items {
                    found.insert(item.title(), item);
                }
            }
            Err(error) => out["command"] = json!({"error": error}),
        }
    }
    let open = open_items(key)?;
    // A look reads every document, which takes minutes in a large library, and pages are fixed meanwhile. What it would
    // open or change is read once more, so a link fixed during the look does not come back.
    let (_, wiki) = local::selection(config, Some(key))?;
    found.retain(|title, item| open.get(title).is_some_and(|was| was["detail"] == item.detail) || still(&wiki, item));
    // What is open stays while no page names it; new ones fill the places left.
    let hands = sorting::hands(key)?;
    let mut sources: Vec<Item> = sources.into_iter().filter(|item| !sorting::settled(hands.get(&item.title()), &item.detail)).collect();
    sources.sort_by_key(|item| !open.contains_key(&item.title()));
    found.extend(sources.into_iter().take(limit).map(|item| (item.title(), item)));
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    let (mut opened, mut updated, mut closed) = (0u64, 0u64, 0u64);
    for (title, item) in &found {
        *kinds.entry(item.kind.clone()).or_default() += 1;
        let count = match open.get(title) {
            None => &mut opened,
            Some(was) if was["detail"] != item.detail => &mut updated,
            Some(_) => continue,
        };
        let body = json!({"kind": item.kind, "target": item.target, "detail": item.detail, "by": item.by});
        records::store(key, "librarian", title, QUERY, &body.to_string(), OPEN)?;
        *count += 1;
    }
    for (title, item) in &open {
        if found.contains_key(title) {
            continue;
        }
        let kind = item["kind"].as_str().unwrap_or_default();
        if item["by"] == "command" && !answered {
            *kinds.entry(kind.to_owned()).or_default() += 1;
            continue;
        }
        let body = json!({"kind": kind, "target": item["target"], "closed": "no longer found"});
        records::store(key, "librarian", title, QUERY, &body.to_string(), DONE)?;
        closed += 1;
    }
    out["open"] = json!(kinds.values().sum::<u64>());
    out["opened"] = json!(opened);
    out["updated"] = json!(updated);
    out["closed"] = json!(closed);
    out["kinds"] = json!(kinds);
    let sorted = sorting::limit()?;
    if sorted > 0 {
        out["sort"] = sorting::step(config, key, interval, sorted)?;
    }
    out["fix"] = fix(config, key, interval, sorted > 0)?;
    Ok(out)
}

/// Whether a link item is in its page as it is now; only the names still there are kept. Other kinds are taken as found.
fn still(wiki: &Path, item: &mut Item) -> bool {
    if item.kind != BROKEN_LINK {
        return true;
    }
    let Ok(text) = std::fs::read_to_string(wiki.join(&item.target)) else { return false };
    let now = linked(&text);
    let left: Vec<Value> = item.detail["missing"].as_array().into_iter().flatten().filter(|w| now.iter().any(|n| Some(n.as_str()) == w.as_str())).cloned().collect();
    let any = !left.is_empty();
    item.detail = json!({"missing": left});
    any
}

/// Open items go, in the order of `list`, to LIBRARY_WORK_COMMAND, or through the courier with LIBRARY_PICK_COURIER=1,
/// to be fixed in the wiki. The fix is not taken on trust: the next look closes the item only if it is no longer found.
/// An item handed and still open waits RETRY_CYCLES intervals before it is handed again. When items are sorted, only
/// those left for an agent go.
fn fix(config: &Path, key: &str, interval: Duration, sorted: bool) -> Result<Value> {
    let command = pick::setting("LIBRARY_WORK_COMMAND")?;
    let courier = pick::setting("LIBRARY_PICK_COURIER")?.is_some_and(|v| v.trim() == "1");
    let ask = match (&command, courier) {
        (Some(command), _) => pick::Ask::Command(command, pick::cap(interval)?),
        (None, true) => pick::Ask::Courier,
        (None, false) => return Ok(json!({"reason": "no LIBRARY_WORK_COMMAND"})),
    };
    // 0 hands out nothing: whoever reads the list takes the work from it.
    let limit = match pick::setting("LIBRARY_WORK_LIMIT")? {
        Some(v) if v.trim() == "0" => 0,
        _ => pick::limit("LIBRARY_WORK_LIMIT", FIX_LIMIT)?,
    };
    let (_, wiki) = local::selection(config, Some(key))?;
    let mut last = BTreeMap::new();
    for row in records::in_librarian_room(key, FIXES)? {
        last.insert(row["question"].as_str().unwrap_or_default().to_owned(), row["at"].as_str().unwrap_or_default().to_owned());
    }
    let retry = chrono::Duration::from_std(interval * RETRY_CYCLES).unwrap_or(chrono::Duration::MAX);
    let now = chrono::Utc::now();
    let (mut handed, mut waiting, mut failed, mut unfixed) = (Vec::new(), Vec::new(), Vec::new(), 0u64);
    for item in list(key)?["items"].as_array().into_iter().flatten() {
        if sorted && item["hand"]["hand"] != sorting::AGENT {
            continue;
        }
        let name = format!("item {}", item["id"]);
        if let Some(at) = last.get(&name) {
            let since = chrono::DateTime::parse_from_rfc3339(at).map(|at| now.signed_duration_since(at));
            if since.is_err() || since.is_ok_and(|since| since < retry) {
                unfixed += 1;
                continue;
            }
        }
        if handed.len() + waiting.len() + failed.len() >= limit {
            continue;
        }
        let input = json!({"task": "fix a work-list item", "library": key, "wiki": wiki, "item": item, "how": HOW_FIX});
        match ask.ask(key, &format!("fix {name}"), &input)? {
            pick::Answer::Waiting => waiting.push(item["id"].clone()),
            pick::Answer::Ready(reply) => {
                records::store(key, "librarian", &name, FIXES, &json!({"reply": reply}).to_string(), "work-list:handed")?;
                handed.push(item["id"].clone());
            }
            pick::Answer::Failed(error) => failed.push(json!({"id": item["id"], "error": error})),
        }
    }
    Ok(json!({"handed": handed, "waiting": waiting, "failed": failed, "unfixed": unfixed}))
}

/// The open items of library key: the most valued first, those without a value behind them, and the newest first
/// among equals.
pub fn list(key: &str) -> Result<Value> {
    let mut items = open_items(key)?;
    for row in records::in_librarian_room(key, VALUES)? {
        if let Some(item) = row["question"].as_str().and_then(|title| items.get_mut(title)) {
            item["value"] = serde_json::from_str(row["answer"].as_str().unwrap_or_default())
                .map_err(|e| format!("work-value record {}: {e}", row["id"]))?;
        }
    }
    let hands = sorting::hands(key)?;
    for (title, item) in &mut items {
        if let Some(hand) = sorting::hand(hands.get(title), item) {
            item["hand"] = json!({"hand": hand["hand"], "why": hand["why"]});
        }
    }
    let mut items: Vec<Value> = items.into_values().collect();
    let worth = |item: &Value| item["value"]["value"].as_f64().unwrap_or(-1.0);
    items.sort_by(|a, b| worth(b).total_cmp(&worth(a)).then_with(|| b["id"].as_i64().cmp(&a["id"].as_i64())));
    Ok(json!({"library": key, "items": items}))
}

/// Keeps what open items are worth: {"items": [{"id", "value", "by", "why"}]}, a value from 0 to 1 for each. The value
/// belongs to what the item is about, so it stays when the item is found again with other details, and a later value
/// takes its place. One wrong row keeps none; an item closed meanwhile is passed over.
pub fn value(key: &str, given: &str) -> Result<Value> {
    let given: Value = serde_json::from_str(given).map_err(|e| format!("--work-value reads JSON on standard input: {e}"))?;
    let rows = given["items"].as_array().ok_or("--work-value needs an items list")?;
    let titles: BTreeMap<i64, String> =
        open_items(key)?.into_iter().filter_map(|(title, item)| Some((item["id"].as_i64()?, title))).collect();
    let (mut keep, mut not_open) = (Vec::new(), Vec::new());
    for row in rows {
        let id = row["id"].as_i64().ok_or_else(|| format!("a value needs the id of its item: {row}"))?;
        let value = row["value"].as_f64().filter(|v| (0.0..=1.0).contains(v)).ok_or_else(|| format!("a value is a number from 0 to 1: {row}"))?;
        let by = row["by"].as_str().map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| format!("a value needs by, who gave it: {row}"))?;
        match titles.get(&id) {
            Some(title) => keep.push((title, json!({"value": value, "by": by, "why": row["why"]}))),
            None => not_open.push(id),
        }
    }
    for (title, body) in &keep {
        records::store(key, "librarian", title, VALUES, &body.to_string(), VALUED)?;
    }
    Ok(json!({"library": key, "valued": keep.len(), "not_open": not_open}))
}

/// The open items by their title: the latest record of each says it was found.
fn open_items(key: &str) -> Result<BTreeMap<String, Value>> {
    let mut open = BTreeMap::new();
    for row in records::in_librarian_room(key, QUERY)? {
        let title = row["question"].as_str().unwrap_or_default().to_owned();
        if row["source"] == OPEN {
            let mut item: Value = serde_json::from_str(row["answer"].as_str().unwrap_or_default())
                .map_err(|e| format!("work-list record {}: {e}", row["id"]))?;
            item["id"] = row["id"].clone();
            item["found"] = row["at"].clone();
            open.insert(title, item);
        } else {
            open.remove(&title);
        }
    }
    Ok(open)
}

/// How a name is compared: letter case and the way Hangul is composed do not make two names.
fn fold(name: &str) -> String {
    local::casefold(&shelf::compose_hangul(name.trim()))
}

/// How a title is compared: as a name, and the spaces between its words do not count.
fn same(title: &str) -> String {
    fold(&title.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// What a link may call a document: its path and its file name, each with and without the extension.
fn named(path: &str) -> Vec<String> {
    let path = path.strip_prefix("shelf:").unwrap_or(path);
    let file = path.rsplit('/').next().unwrap_or(path);
    let bare = |name: &str| name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_owned();
    vec![fold(path), fold(&bare(path)), fold(file), fold(&bare(file))]
}

/// The next link of a line: where it starts, what stands between its brackets, and where the text after it starts. A
/// name may hold brackets of its own, as [[[Notice] Plan]] or [[Patent[2020-1]]]; a bracket with no partner before the
/// name belongs to the text around the link.
pub(crate) fn next_link(text: &str) -> Option<(usize, &str, usize)> {
    let open = |s: &str| s.matches('[').count() > s.matches(']').count();
    let first = text.find("[[")? + 2;
    let mut end = first + text[first..].find("]]")?;
    let mut from = first + text[first..end].rfind("[[").map_or(0, |k| k + 2);
    while text[from..end].starts_with('[') && open(&text[from..end]) {
        if text[from + 1..end].contains('[') && text[end + 2..].starts_with(']') {
            break;
        }
        from += 1;
    }
    if open(&text[from..end]) && text[end + 2..].starts_with(']') {
        end += 1;
    }
    Some((from - 2, &text[from..end], end + 2))
}

/// The names a page links to with [[name]], [[name|label]] or [[name#heading]], in the order written. In a table the
/// bar is written \|, so [[name\|label]] names name. Code, fenced or in a span, is not read: a shell test such as
/// [[ -f file ]] is not a link.
fn linked(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("\u{60}\u{60}\u{60}") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        // Every second piece between backticks is a code span.
        for prose in line.split('\u{60}').step_by(2) {
            let mut rest = prose;
            while let Some((_, inner, end)) = next_link(rest) {
                rest = &rest[end..];
                let name = inner.split(['|', '#']).next().unwrap_or_default().trim().trim_end_matches('\\').trim_end();
                if !name.is_empty() && !names.iter().any(|n| n == name) {
                    names.push(name.to_owned());
                }
            }
        }
    }
    names
}

/// How many originals that no page names are open at once. Unset or 0: they are not looked for.
fn source_limit() -> Result<usize> {
    match pick::setting("LIBRARY_SOURCE_LIMIT")? {
        Some(v) => v.trim().parse().map_err(|_| "LIBRARY_SOURCE_LIMIT must be a whole number".into()),
        None => Ok(0),
    }
}

/// What a page names as its sources: the `sources` of its front matter, its links of both forms and its code spans. A
/// name may carry the lines it speaks of, as notes.txt:12 or notes.txt#L3-9.
fn cited(text: &str) -> Vec<String> {
    let mut names = linked(text);
    if let Some(rest) = text.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---")
    {
        let mut inside = false;
        for line in rest[..end].lines() {
            let value = if let Some(value) = line.strip_prefix("sources:").or_else(|| line.strip_prefix("source:")) {
                inside = true;
                value.trim()
            } else if let Some(value) = line.trim_start().strip_prefix("- ").filter(|_| inside) {
                value.trim()
            } else {
                inside = false;
                continue;
            };
            match serde_json::from_str::<Vec<String>>(value) {
                Ok(list) => names.extend(list),
                Err(_) if value.starts_with('[') => names.extend(value.trim_matches(['[', ']']).split(',').map(unquoted)),
                Err(_) => names.push(unquoted(value)),
            }
        }
    }
    for line in text.lines() {
        names.extend(line.split('\u{60}').skip(1).step_by(2).map(str::to_owned));
        names.extend(line.split("](").skip(1).map(|rest| target(rest).to_owned()));
    }
    names.iter().map(|name| without_lines(name).to_owned()).collect()
}

/// Where a written link goes, from the text after its `](`: up to the bracket that closes it.
fn target(rest: &str) -> &str {
    if let Some(inner) = rest.strip_prefix('<') {
        return inner.split('>').next().unwrap_or(inner);
    }
    let mut depth = 0;
    let end = rest.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth < 0
    });
    rest[..end.unwrap_or(rest.len())].trim()
}

fn without_lines(name: &str) -> &str {
    let lines = |tail: &str| !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit() || c == '-');
    match name.rsplit_once("#L").or_else(|| name.rsplit_once(':')) {
        Some((path, tail)) if lines(tail) => path,
        _ => name,
    }
}

fn unquoted(value: &str) -> String {
    value.trim().trim_matches(['"', '\'']).trim().to_owned()
}

/// A path and every shorter path it ends in, down to the file name.
fn endings(path: &str) -> impl Iterator<Item = &str> {
    std::iter::once(path).chain(path.match_indices('/').map(|(at, _)| &path[at + 1..]))
}

/// How many of the paths have each ending.
fn shared<'a>(paths: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    let mut count = BTreeMap::new();
    for ending in paths.flat_map(endings) {
        *count.entry(ending).or_default() += 1;
    }
    count
}

/// The originals no page names. A page names one by its shelf path or by an ending of it, down to the file name, that
/// no other original has; it names a folder of originals the same way. `shelves` are the names of the shelves: a whole
/// shelf is not a source.
fn unnamed(originals: Vec<(String, String)>, named: &BTreeSet<String>, folders: &BTreeSet<String>, shelves: &[String]) -> Vec<Item> {
    let paths: Vec<String> = originals.iter().map(|(path, _)| fold(path.strip_prefix("shelf:").unwrap_or(path))).collect();
    let over = |path: &'_ str| -> Vec<String> {
        path.match_indices('/').map(|(at, _)| path[..at].to_owned()).filter(|folder| !shelves.contains(folder)).collect()
    };
    let all: BTreeSet<String> = paths.iter().flat_map(|path| over(path)).collect();
    let (files, dirs) = (shared(paths.iter().map(String::as_str)), shared(all.iter().map(String::as_str)));
    let is_in = |path: &str, count: &BTreeMap<&str, usize>, names: &BTreeSet<String>| {
        names.contains(path) || endings(path).any(|end| count[end] == 1 && names.contains(end))
    };
    originals
        .iter()
        .zip(&paths)
        .filter(|(_, path)| !is_in(path, &files, named) && !over(path).iter().any(|folder| is_in(folder, &dirs, folders)))
        .map(|((path, text), _)| Item { kind: NEW_SOURCE.into(), target: path.clone(), detail: json!({"text": text}), by: "code" })
        .collect()
}

/// A link the list leaves alone: an address, or a file that is not a page. The index holds the text of shelf
/// originals, not every file a shelf has, so a link to a picture or a PDF cannot be said to be broken.
fn outside(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    name.contains("://")
        || file.rsplit_once('.').is_some_and(|(_, ext)| {
            !ext.is_empty() && ext.len() <= 5 && ext != "md" && ext.chars().all(|c| c.is_ascii_alphanumeric())
        })
}

/// What code finds in the pages of knowledge (not shelf originals, not filed answers): links that name no document
/// by its path, file name or title, and titles more than one page has. When `sources` are looked for, also the
/// originals no page names, each with the hash of its text.
fn by_code(config: &Path, key: &str, sources: bool) -> Result<(Vec<Item>, Vec<Item>)> {
    let (mut originals, mut cites, mut folders) = (Vec::new(), BTreeSet::new(), BTreeSet::new());
    let mut names = BTreeSet::new();
    let mut titles = BTreeSet::new();
    let mut pages: Vec<(String, Vec<String>, Option<String>)> = Vec::new();
    let mut original = |path: String, hash: String| {
        if sources && passage::parse(&path).is_none() {
            originals.push((path, hash));
        }
    };
    let mut page = |path: String, text: String| {
        names.extend(named(&path));
        if let Some(title) = local::title(&text) {
            titles.insert(same(title));
        }
        if links::page(&path) {
            if sources {
                for name in cited(&text) {
                    let name = fold(name.strip_prefix("shelf:").unwrap_or(&name));
                    cites.extend(endings(&name).map(str::to_owned));
                    // A folder is written as a path; a plain word or a web address is not one.
                    if name.contains('/') && !name.contains("://") {
                        folders.extend(endings(name.trim_end_matches('/')).map(str::to_owned));
                    }
                }
            }
            let title = local::title(&text).map(str::to_owned);
            pages.push((path, linked(&text), title));
        }
    };
    let shelf = local::each_page_beside_index(config, key, &mut |path, text| {
        page(path, text);
        Ok(())
    })?;
    match shelf {
        Some(shelf) => {
            for local::Original { path, title, hash } in shelf {
                names.extend(named(&path));
                titles.insert(same(&title));
                original(path, hash);
            }
        }
        None => local::each_page(config, key, &mut |path, text| {
            if path.starts_with("shelf:") {
                original(path.clone(), local::hash_of(&text));
            }
            page(path, text);
            Ok(())
        })?,
    }
    let mut items = Vec::new();
    let mut titled: BTreeMap<String, Vec<(&str, &str)>> = BTreeMap::new();
    for (path, links, title) in &pages {
        let missing: Vec<&String> = links
            .iter()
            .filter(|name| {
                let last = name.rsplit('/').next().unwrap_or(name);
                !outside(name) && !names.contains(&fold(name)) && !names.contains(&fold(last)) && !titles.contains(&same(name))
            })
            .collect();
        if !missing.is_empty() {
            items.push(Item { kind: BROKEN_LINK.into(), target: path.clone(), detail: json!({"missing": missing}), by: "code" });
        }
        if let Some(title) = title {
            titled.entry(same(title)).or_default().push((path, title));
        }
    }
    for group in titled.values_mut().filter(|group| group.len() > 1) {
        group.sort();
        let paths: Vec<&str> = group.iter().map(|(path, _)| *path).collect();
        items.push(Item { kind: SAME_TITLE.into(), target: group[0].1.to_owned(), detail: json!({"pages": paths}), by: "code" });
    }
    let shelves = match local::Registry::open(config)?.shelf(key)? {
        Some(shelf::Shelf::Named(list)) => list.iter().map(|(name, _)| fold(name)).collect(),
        _ => Vec::new(),
    };
    Ok((items, unnamed(originals, &cites, &folders, &shelves)))
}

/// What the operator's command reports. It reads {"library", "wiki"} as JSON on standard input and prints as its last
/// line {"items": [{"kind", "target", "detail"}]}: every item it finds now, the ones it reported before as well.
fn by_command(command: &str, config: &Path, key: &str, cap: Duration) -> Result<Vec<Item>> {
    let (_, wiki) = local::selection(config, Some(key))?;
    let reply = pick::run(command, &json!({"library": key, "wiki": wiki}), cap)?;
    let rows = reply["items"].as_array().ok_or("the check command's last line needs an items list")?;
    rows.iter()
        .map(|row| {
            let text = |name: &str| {
                row[name].as_str().map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| format!("a check item needs {name}: {row}"))
            };
            let (kind, target) = (text("kind")?, text("target")?);
            if kind.contains(char::is_whitespace) {
                return Err(format!("a check item's kind is one word: {kind:?}"));
            }
            if [BROKEN_LINK, SAME_TITLE, NEW_SOURCE].contains(&kind) {
                return Err(format!("the check command reported {kind}, a kind the librarian finds itself"));
            }
            Ok(Item { kind: kind.to_owned(), target: target.to_owned(), detail: row["detail"].clone(), by: "command" })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read_outside_code_and_named_once() {
        let fence = "\u{60}".repeat(3);
        let text = format!(
            "See [[a]], [[b|label]], [[c#part]] and [[a]].\n{fence}\n[[ -f x ]]\n{fence}\nA \u{60}[[span]]\u{60} and [[#here]].\n"
        );
        assert_eq!(linked(&text), ["a", "b", "c"]);
    }

    /// A document may be called "[Notice] Plan" or "Patent[2020-1]". The list and the repair must read the same name,
    /// or the item stays open every night.
    #[test]
    fn names_that_hold_brackets_are_listed_and_repaired_alike() {
        for (line, name, plain) in [
            ("- [[[Notice] Plan 1]] x", "[Notice] Plan 1", "- [Notice] Plan 1 x"),
            ("- [[Patent[2020-1]]] x", "Patent[2020-1]", "- Patent[2020-1] x"),
            ("- [[[A] Patent[2020-1]]] x", "[A] Patent[2020-1]", "- [A] Patent[2020-1] x"),
            ("1 [[[Common]] stock]", "Common", "1 [Common stock]"),
            ("[[[[Deal]] paper]]", "Deal", "[[Deal paper]]"),
            ("- [[a|[b] c]]", "a", "- [b] c"),
        ] {
            assert_eq!(linked(line), [name], "{line}");
            let picks = BTreeMap::from([(name.to_owned(), None)]);
            assert_eq!(sorting::relink(line, &picks).0, plain, "{line}");
        }
    }

    #[test]
    fn a_document_is_named_by_path_or_file_with_or_without_its_extension() {
        let names = named("shelf:Reports/Plan.PDF");
        for name in ["reports/plan.pdf", "reports/plan", "plan.pdf", "plan"] {
            assert!(names.contains(&name.to_owned()), "{name}: {names:?}");
        }
        assert!(outside("https://example.org/page") && outside("photo.png") && !outside("v1.2 notes") && !outside("page.md"));
    }
}
