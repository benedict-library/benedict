//! What a search shows beside its hits from the registry alone: today's pages (sections.today), the terms of a
//! terms file found in the question (terms), and the meeting room's tasks that share the question's words
//! (sections.tasks, on unless false), and the tools a tools file names for the question's work (tools). A session (--session or LIBRARY_SESSION) is not shown the same side line twice.
use crate::local::Registry;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, String>;

/// The section choices this search shows; others (such as meeting_vars and decisions) stay for a deployment's own
/// room client or its side command, and a search names them as not used here.
const SHOWN: [&str; 2] = ["today", "tasks"];

fn positive(v: &Value) -> bool {
    v.as_u64().is_some_and(|n| n >= 1)
}

/// Refuse section and terms choices of the wrong shape when the registry is read.
pub(crate) fn check(key: &str, row: &Value) -> Result<()> {
    if let Some(sections) = row.get("sections") {
        let sections = sections.as_object().ok_or_else(|| format!("sections must be an object: {key}"))?;
        if let Some(today) = sections.get("today") {
            let dirs_ok = today.get("dirs").is_none_or(|d| {
                d.as_array().is_some_and(|l| {
                    l.iter().all(|v| {
                        v.as_str().is_some_and(|s| {
                            let p = Path::new(s);
                            !s.is_empty() && !p.is_absolute() && !p.components().any(|c| c == std::path::Component::ParentDir)
                        })
                    })
                })
            });
            if !today.is_object() || !dirs_ok || today.get("n").is_some_and(|n| !positive(n)) {
                return Err(format!("sections.today takes dirs (relative folders inside wiki_root) and n: {key}"));
            }
        }
        if let Some(tasks) = sections.get("tasks")
            && !(tasks.is_boolean() || tasks.is_object() && tasks.get("n").is_none_or(positive))
        {
            return Err(format!("sections.tasks is false, true or {{\"n\": N}}: {key}"));
        }
    }
    if row.get("terms").is_some_and(|t| t.as_str().is_none_or(|s| s.trim().is_empty())) {
        return Err(format!("terms names a JSON file beside the registry: {key}"));
    }
    if row.get("tools").is_some_and(|t| t.as_str().is_none_or(|s| s.trim().is_empty())) {
        return Err(format!("tools names a JSON file beside the registry: {key}"));
    }
    Ok(())
}

/// The section choices of a row this search does not show.
pub(crate) fn unused(row: &Value) -> Vec<String> {
    row["sections"]
        .as_object()
        .map(|s| s.keys().filter(|k| !SHOWN.contains(&k.as_str())).map(|k| format!("sections.{k}")).collect())
        .unwrap_or_default()
}

/// The question's words for names: runs of Hangul syllables or ASCII letters and digits, two or more long,
/// the eight longest.
fn name_words(text: &str) -> Vec<String> {
    let mut words = BTreeSet::new();
    let mut run = String::new();
    let mut kind = 0u8;
    for c in text.chars().chain(std::iter::once(' ')) {
        let k = if ('가'..='힣').contains(&c) {
            1
        } else if c.is_ascii_alphanumeric() {
            2
        } else {
            0
        };
        if k != kind {
            if kind != 0 && run.chars().count() >= 2 {
                words.insert(run.to_lowercase());
            }
            run.clear();
            kind = k;
        }
        if k != 0 {
            run.push(c);
        }
    }
    let mut words: Vec<String> = words.into_iter().collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    words.truncate(8);
    words
}

/// Whether a page name begins with the day, alone or after a number and an underscore (YYMMDD or NN_YYMMDD).
fn dated(name: &str, day: &str) -> bool {
    if name.starts_with(day) {
        return true;
    }
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && name[digits..].strip_prefix('_').is_some_and(|rest| rest.starts_with(day))
}

/// Pages whose names begin with today's date, newest first in each folder, that hold a word of the question;
/// None without the choice.
pub(crate) fn today(reg: &Registry, key: &str, text: &str) -> Result<Option<Vec<String>>> {
    let row = &reg.rows[key];
    let Some(cfg) = row["sections"].get("today") else {
        return Ok(None);
    };
    let root = reg.root(key)?;
    let dirs: Vec<&str> = cfg["dirs"]
        .as_array()
        .or_else(|| row["dirs"].as_array())
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_else(|| vec![""]);
    let n = cfg["n"].as_u64().unwrap_or(8) as usize;
    let day = chrono::Local::now().format("%y%m%d").to_string();
    let mut names = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(root.join(dir)) else { continue };
        let mut found: Vec<(std::time::SystemTime, String)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let at = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                dated(&name, &day).then_some((at, name))
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        names.extend(found.into_iter().map(|(_, name)| name));
    }
    let words = name_words(text);
    let shown = names
        .into_iter()
        .take(40)
        .filter(|name| {
            let name = name.to_lowercase();
            words.is_empty() || words.iter().any(|w| name.contains(w.as_str()))
        })
        .take(n)
        .collect();
    Ok(Some(shown))
}

/// Entries of the terms file whose standard word or an alias is in the question: the longest five, each as
/// "alias → standard (§part): what it is". None without the choice.
pub(crate) fn terms(reg: &Registry, key: &str, text: &str) -> Result<Option<Vec<String>>> {
    let Some(file) = reg.rows[key]["terms"].as_str() else {
        return Ok(None);
    };
    let path = reg.path.parent().unwrap_or(Path::new(".")).join(file);
    let entries: Value = serde_json::from_slice(&fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let entries = entries.as_array().ok_or_else(|| format!("{}: terms must be a list", path.display()))?;
    let field = |e: &Value, ko: &str, en: &str| e.get(ko).or_else(|| e.get(en)).cloned().unwrap_or(Value::Null);
    let text = text.to_lowercase();
    let mut found: Vec<(usize, String)> = Vec::new();
    for e in entries {
        let standard = field(e, "표준어", "term");
        let Some(standard) = standard.as_str().filter(|s| !s.is_empty()) else { continue };
        let aliases = field(e, "별칭", "aliases");
        let mut names = vec![(standard.to_owned(), standard.to_owned())];
        for a in aliases.as_array().into_iter().flatten().filter_map(Value::as_str) {
            names.push((a.to_owned(), format!("{a} → {standard}")));
        }
        let Some((_, label)) = names.into_iter().find(|(w, _)| !w.is_empty() && text.contains(&w.to_lowercase())) else {
            continue;
        };
        let meaning: String = field(e, "실체", "meaning").as_str().unwrap_or("").chars().take(120).collect();
        let part = field(e, "절", "section");
        let line = match part.as_str().filter(|p| !p.is_empty()) {
            Some(p) => format!("{label} (§{p}): {meaning}"),
            None => format!("{label}: {meaning}"),
        };
        found.push((label.chars().count(), line));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok(Some(found.into_iter().take(5).map(|(_, l)| l).collect()))
}

/// Entries of the tools file (row `tools`, a JSON list beside the registry) whose name or one of whose words is in
/// the question: what the library already has for the work, so an agent tries it before making a new way. Each shows
/// as "name — what it does (where)", most words found first, five at most. None without the choice.
pub(crate) fn tools(reg: &Registry, key: &str, text: &str) -> Result<Option<Vec<String>>> {
    let Some(file) = reg.rows[key]["tools"].as_str() else {
        return Ok(None);
    };
    let path = reg.path.parent().unwrap_or(Path::new(".")).join(file);
    let entries: Value = serde_json::from_slice(&fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let entries = entries.as_array().ok_or_else(|| format!("{}: tools must be a list", path.display()))?;
    let field = |e: &Value, en: &str, ko: &str| e.get(en).or_else(|| e.get(ko)).and_then(Value::as_str).unwrap_or("").trim().to_owned();
    let text = text.to_lowercase();
    let mut found: Vec<(usize, String)> = Vec::new();
    for e in entries {
        let name = field(e, "name", "이름");
        if name.is_empty() {
            continue;
        }
        let words = e.get("words").or_else(|| e.get("낱말")).and_then(Value::as_array);
        let hits = std::iter::once(name.as_str())
            .chain(words.into_iter().flatten().filter_map(Value::as_str))
            .filter(|w| !w.trim().is_empty() && text.contains(&w.trim().to_lowercase()))
            .count();
        if hits == 0 {
            continue;
        }
        let mut line = name.clone();
        let does: String = field(e, "does", "하는 일").chars().take(160).collect();
        if !does.is_empty() {
            line += &format!(" — {does}");
        }
        let at = field(e, "where", "자리");
        if !at.is_empty() {
            line += &format!(" ({at})");
        }
        found.push((hits, line));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok(Some(found.into_iter().take(5).map(|(_, l)| l).collect()))
}

/// The meeting room's tasks that share two words with the question (all its words when it has fewer), newest
/// first, at most five (sections.tasks.n). None when records are off or sections.tasks is false.
pub(crate) fn tasks(key: &str, row: &Value, question: &str, query: &str) -> Result<Option<Vec<Value>>> {
    let cfg = &row["sections"]["tasks"];
    if *cfg == json!(false) || !crate::records::enabled() {
        return Ok(None);
    }
    let n = cfg["n"].as_u64().unwrap_or(5) as usize;
    let mine: BTreeSet<String> = crate::local::words(question).chain(crate::local::words(query)).collect();
    let need = mine.len().min(2);
    if need == 0 {
        return Ok(None);
    }
    let all = crate::records::recall(key, "query", "meeting/task")?;
    let mut shown: Vec<Value> = all["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["room"] == "meeting")
        .filter(|r| {
            let theirs: BTreeSet<String> = crate::local::words(r["question"].as_str().unwrap_or("")).collect();
            mine.intersection(&theirs).count() >= need
        })
        .map(|r| json!({"id":r["id"],"question":r["question"]}))
        .collect();
    shown.reverse();
    shown.truncate(n);
    Ok(Some(shown))
}

/// The side lines a session was already shown. Without a session nothing is left out or kept.
pub(crate) struct Seen {
    file: Option<PathBuf>,
    shown: HashSet<String>,
    new: Vec<String>,
    pub(crate) left_out: usize,
}

impl Seen {
    /// --all shows every line and still remembers them for the session.
    pub(crate) fn open(reg: &Registry, session: Option<&str>, all: bool) -> Seen {
        let file = session.filter(|s| !s.trim().is_empty()).map(|s| {
            let hash = Sha256::digest(format!("{}\0{s}", reg.path.display()).as_bytes());
            std::env::temp_dir().join("benedict-seen").join(format!("{:.16}", format!("{hash:x}")))
        });
        let shown = match (&file, all) {
            (Some(f), false) => fs::read_to_string(f).unwrap_or_default().lines().map(str::to_owned).collect(),
            _ => HashSet::new(),
        };
        Seen { file, shown, new: Vec::new(), left_out: 0 }
    }

    /// Whether to show a line of a section; a shown line is kept for the session.
    pub(crate) fn keep(&mut self, section: &str, line: &str) -> bool {
        if self.file.is_none() {
            return true;
        }
        let id = format!("{section}\t{}", line.replace('\n', " "));
        if self.shown.contains(&id) {
            self.left_out += 1;
            return false;
        }
        self.shown.insert(id.clone());
        self.new.push(id);
        true
    }

    /// The side command's lines: headings, blank lines and notes in parentheses always stay.
    pub(crate) fn side(&mut self, output: &str) -> String {
        let mut out = String::new();
        for line in output.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') || t.starts_with('(') || self.keep("side", line) {
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }

    /// Add the lines shown now to the session's file; a session that cannot be kept only shows everything again.
    pub(crate) fn save(&self) {
        let Some(file) = &self.file else { return };
        if self.new.is_empty() {
            return;
        }
        if let Some(dir) = file.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = f.write_all((self.new.join("\n") + "\n").as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_name_is_of_the_day_alone_or_after_a_number() {
        assert!(dated("261130_plan.md", "261130"));
        assert!(dated("01_261130_plan.md", "261130"));
        assert!(!dated("261129_plan.md", "261130"));
        assert!(!dated("x261130.md", "261130"));
    }

    #[test]
    fn name_words_are_hangul_or_ascii_runs_of_two_or_more() {
        assert_eq!(name_words("베네딕트 곁 search a"), ["search", "베네딕트"]);
    }
}


/// When the inside answer looks thin, the step that fills it from a public source (#46): no hits, or fewer than half
/// of the question's words in the top three hits' paths, titles and excerpts (a word of three letters or more also
/// counts without its last letter, so a Korean ending does not hide it). Only a hint — web-source sends public search
/// terms outside the library and takes minutes, so nothing runs by itself.
pub(crate) fn web_hint(key: &str, question: &str, hits: &Value) -> Option<String> {
    let words: Vec<String> = question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect();
    let top: Vec<&Value> = hits.as_array().map(|a| a.iter().take(3).collect()).unwrap_or_default();
    let seen = top
        .iter()
        .map(|h| ["path", "title", "excerpt"].map(|k| h[k].as_str().unwrap_or("")).join(" "))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let found = words
        .iter()
        .filter(|w| {
            let n = w.chars().count();
            seen.contains(w.as_str()) || (n >= 3 && seen.contains(&w.chars().take(n - 1).collect::<String>()))
        })
        .count();
    if !top.is_empty() && found * 2 >= words.len() {
        return None;
    }
    Some(format!("benedict web-source --library {key} --question ORIGINAL PUBLIC_QUERY SOURCE_URL"))
}

#[cfg(test)]
mod web_hint_tests {
    use super::web_hint;
    use serde_json::json;

    #[test]
    fn thin_inside_evidence_points_to_the_web_step_and_a_good_match_does_not() {
        let hits = json!([{"path": "queries/example_전시_사이트_개발_비용.md", "title": "전시 사이트 개발 비용"}]);
        assert!(web_hint("crew", "전시 사이트 개발 비용", &hits).is_none());
        let off = json!([{"path": "entities/회의록.md", "title": "주간 회의"}]);
        let hint = web_hint("crew", "SW기술자 평균임금 일 단가", &off).expect("thin evidence gets the hint");
        assert!(hint.contains("web-source --library crew"), "{hint}");
        assert!(web_hint("crew", "무엇이든", &json!([])).is_some());
    }
}
