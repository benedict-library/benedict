//! Families of shelf originals: the versions and the formats of one document (a draft and its final, the HWP and the
//! PDF printed from it) are one family. The librarian groups them each cycle. A search shows a family once, at its
//! representative, and `benedict families` lists them, so that a file explorer can fold a family into one line.
//!
//! Two originals are one family when, in the same folder, their names are the same once the version words are taken
//! out (final, draft, v2, a date, 최종, 초안, 수정본, …), or both names carry the same document number
//! (`LIBRARY_FAMILY_ID`, a pattern such as `[A-Z]{2}\d{4}-\d{3}`), or when the librarian read the same text from
//! both (in any folder). The representative is the newest original that can be edited; a PDF or a picture is a
//! printed copy and comes after it. Every original stays on the shelf and can still be read.
use crate::local::Registry;
use crate::records::{Database, backend, project, sqlite};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Instant;

type Result<T> = std::result::Result<T, String>;

/// A token of a file name that only says which version it is.
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:최최종|최종본|최종안|최종|수정본|수정안|수정|초안|검수본|검수|완료|직인날인본|직인날인|날인본|직인|마스킹본|기업송부용|송부용|인쇄본|버전\d*|\d+차|final|draft|copy|v\d*(?:\.\d+)*|ver\d*|rev\d*|\d{6,8})+$",
    )
    .unwrap()
});
/// A copy's number at the end of a name, as a download or a copy adds it: "report (1)".
static COPY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\(\d{1,2}\)$").unwrap());
/// An amount of money in a name ("224백만 원", "3억원"): two versions of one report can differ only in it.
static AMOUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d[\d,.]*(?:(?:조|억|천만|백만|만|천)원?|원)$").unwrap());
/// "224백만 원" reads as one word, so the amount leaves the name whole.
static AMOUNT_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d(?:조|억|천만|백만|만|천))\s+원").unwrap());
/// A part of a document split by chapters ("Ⅲ장", "표지~Ⅱ장"): the parts are one document.
static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:표지~?)?[0-9ivxⅰ-ⅿ]+장$").unwrap());
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s_\-.,()\[\]{}]+").unwrap());

/// Formats a person edits; the others (PDF, pictures, web pages) are copies made from them.
const EDITABLE: [&str; 15] =
    ["hwp", "hwpx", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "odp", "md", "txt"];
/// Formats of documents. Names join only these: a program and its log share a name without being one document.
const DOCUMENT: [&str; 23] = [
    "hwp", "hwpx", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "odp", "md", "txt", "pdf",
    "html", "htm", "png", "jpg", "jpeg", "gif", "webp",
];
/// Text read from an original counts as the same text only when it is at least this long.
const SAME_TEXT_MIN: usize = 200;

fn document_number() -> Result<Option<Regex>> {
    match std::env::var("LIBRARY_FAMILY_ID") {
        Ok(p) if !p.trim().is_empty() => Regex::new(&p).map(Some).map_err(|e| format!("LIBRARY_FAMILY_ID: {e}")),
        _ => Ok(None),
    }
}

/// What two names in one folder share when they are versions of one document.
pub(crate) fn name_key(path: &str, number: Option<&Regex>) -> String {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    // A snapshot kept under "지난버전/<when>_<what>/" is a version of the document in the folder above it.
    let folder = match folder.split('/').position(|s| s == "지난버전") {
        Some(at) => folder.split('/').take(at).collect::<Vec<_>>().join("/"),
        None => folder.to_owned(),
    };
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    if let Some(found) = number.and_then(|n| n.find(stem)) {
        return format!("{folder}\u{1f}#{}", found.as_str().to_uppercase());
    }
    let stem = COPY.replace(stem, "");
    let stem = AMOUNT_SPACE.replace_all(&stem, "${1}원");
    let words: Vec<String> = SEPARATOR
        .split(&stem.to_lowercase())
        .filter(|w| !w.is_empty() && !VERSION.is_match(w) && !AMOUNT.is_match(w) && !PART.is_match(w))
        .map(str::to_owned)
        .collect();
    // A name of version words only ("final.pdf") keeps its whole name.
    let rest = if words.is_empty() { stem.to_lowercase() } else { words.join(" ") };
    format!("{folder}\u{1f}{rest}")
}

fn extension(path: &str) -> String {
    let name = path.rsplit_once('/').map_or(path, |(_, n)| n);
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn editable(path: &str) -> bool {
    EDITABLE.contains(&extension(path).as_str())
}

struct Sets(Vec<usize>);

impl Sets {
    fn find(&mut self, i: usize) -> usize {
        let mut root = i;
        while self.0[root] != root {
            root = self.0[root];
        }
        let mut i = i;
        while self.0[i] != root {
            let next = self.0[i];
            self.0[i] = root;
            i = next;
        }
        root
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[b.max(a)] = b.min(a);
        }
    }
}

/// The families among `originals` (path, modified time) and the text read from some of them: each family with two or
/// more originals, its representative first.
pub(crate) fn group(originals: &[(String, i64)], texts: &HashMap<String, String>, number: Option<&Regex>) -> Vec<Vec<String>> {
    let mut sets = Sets((0..originals.len()).collect());
    let mut by_name: HashMap<String, usize> = HashMap::new();
    let mut by_text: HashMap<[u8; 32], usize> = HashMap::new();
    for (i, (path, _)) in originals.iter().enumerate() {
        if DOCUMENT.contains(&extension(path).as_str()) {
            match by_name.get(&name_key(path, number)) {
                Some(&first) => sets.join(first, i),
                None => {
                    by_name.insert(name_key(path, number), i);
                }
            }
        }
        if let Some(text) = texts.get(path) {
            let words: Vec<&str> = text.split_whitespace().collect();
            if words.iter().map(|w| w.chars().count()).sum::<usize>() >= SAME_TEXT_MIN {
                let hash: [u8; 32] = Sha256::digest(words.join(" ").as_bytes()).into();
                match by_text.get(&hash) {
                    Some(&first) => sets.join(first, i),
                    None => {
                        by_text.insert(hash, i);
                    }
                }
            }
        }
    }
    let mut families: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..originals.len() {
        families.entry(sets.find(i)).or_default().push(i);
    }
    let mut out: Vec<Vec<String>> = families
        .into_values()
        .filter(|members| members.len() > 1)
        .map(|mut members| {
            members.sort_by(|&a, &b| {
                let (pa, ta) = &originals[a];
                let (pb, tb) = &originals[b];
                editable(pb).cmp(&editable(pa)).then(tb.cmp(ta)).then(pa.cmp(pb))
            });
            members.into_iter().map(|i| originals[i].0.clone()).collect()
        })
        .collect();
    out.sort();
    out
}

fn read_texts(key: &str) -> HashMap<String, String> {
    let Ok(Database::Sqlite(path)) = backend() else { return HashMap::new() };
    let Ok(db) = sqlite(&path, false) else { return HashMap::new() };
    let Ok(project) = project() else { return HashMap::new() };
    let Ok(true) = crate::index_store::has_table(&db, "benedict_shelf_text") else { return HashMap::new() };
    let Ok(mut stmt) =
        db.prepare("SELECT path, text FROM benedict_shelf_text WHERE project=?1 AND library=?2 AND status='read'")
    else {
        return HashMap::new();
    };
    stmt.query_map(rusqlite::params![project, key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map(|rows| rows.filter_map(|r| r.ok()).collect())
        .unwrap_or_default()
}

fn store(dir: &Path, key: &str) -> std::path::PathBuf {
    dir.join("families").join(format!("{key}.json"))
}

/// The families of a library's shelf now.
pub(crate) fn families(config: &Path, key: &str) -> Result<Option<Value>> {
    let reg = Registry::open(config)?;
    let Some(root) = reg.shelf_root(key)? else { return Ok(None) };
    let number = document_number()?;
    let mut originals = Vec::new();
    crate::shelf::each_file(&root, &["*".to_string()], &mut |p, _, modified| originals.push((p, modified)))?;
    originals.sort();
    let texts = read_texts(key);
    let groups = group(&originals, &texts, number.as_ref());
    let folded: usize = groups.iter().map(|g| g.len() - 1).sum();
    let list: Vec<Value> = groups
        .iter()
        .map(|g| json!({"latest": format!("shelf:{}", g[0]), "members": g.iter().map(|p| format!("shelf:{p}")).collect::<Vec<_>>()}))
        .collect();
    Ok(Some(json!({"library": key, "originals": originals.len(), "families": list, "folded": folded})))
}

/// A librarian step: group the shelf and keep the families where a search finds them.
pub fn refresh(config: &Path, key: &str) -> Value {
    let started = Instant::now();
    let run = || -> Result<Value> {
        let Some(found) = families(config, key)? else {
            return Ok(json!({"status":"not_configured","reason":"the library has no shelf"}));
        };
        save(&crate::rooms::data_dir(), key, &found)?;
        Ok(json!({"status":"ok","originals":found["originals"],"families":found["families"].as_array().map_or(0, Vec::len),
            "folded":found["folded"],"seconds":(started.elapsed().as_secs_f64() * 10.0).round() / 10.0}))
    };
    run().unwrap_or_else(|e| json!({"status":"failed","error":e}))
}

/// Keep the families of this grouping in place of the last one.
fn save(dir: &Path, key: &str, found: &Value) -> Result<()> {
    let path = store(dir, key);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    crate::files::atomic(&path, found.to_string().as_bytes(), false)
}

/// Each original of a family the librarian last grouped: its representative and how many versions the family has.
pub(crate) fn lookup(key: &str) -> HashMap<String, (String, u64)> {
    lookup_in(&crate::rooms::data_dir(), key)
}

fn lookup_in(dir: &Path, key: &str) -> HashMap<String, (String, u64)> {
    let Ok(text) = std::fs::read_to_string(store(dir, key)) else { return HashMap::new() };
    let Ok(found) = serde_json::from_str::<Value>(&text) else { return HashMap::new() };
    let mut map = HashMap::new();
    for family in found["families"].as_array().into_iter().flatten() {
        let (Some(latest), Some(members)) = (family["latest"].as_str(), family["members"].as_array()) else { continue };
        for member in members.iter().filter_map(Value::as_str) {
            map.insert(member.to_owned(), (latest.to_owned(), members.len() as u64));
        }
    }
    map
}

/// `benedict families [--library KEY]`: the families of the library's shelf, representative first.
pub(crate) fn run(config: &Path, key: Option<&str>) -> Result<Value> {
    if let Some(found) = crate::local::families_at_gate(config, key)? {
        return Ok(found);
    }
    let reg = Registry::open(config)?;
    let key = reg.key(key)?.to_owned();
    Ok(families(config, &key)?.unwrap_or_else(|| json!({"library": key, "families": [], "reason": "the library has no shelf"})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn originals(names: &[(&str, i64)]) -> Vec<(String, i64)> {
        names.iter().map(|(p, t)| ((*p).to_owned(), *t)).collect()
    }

    #[test]
    fn version_words_and_copy_numbers_leave_the_name_of_the_document() {
        let key = |p| name_key(p, None);
        assert_eq!(key("a/보고서_최종.hwp"), key("a/보고서_초안.pdf"));
        assert_eq!(key("a/plan-v2 final.docx"), key("a/plan_draft.docx"));
        assert_eq!(key("a/흐름_버전3.html"), key("a/흐름_버전4.html"));
        assert_eq!(key("a/보고서(2차 수정본).hwpx"), key("a/보고서.hwpx"));
        assert_eq!(key("a/report (1).pdf"), key("a/report.pdf"));
        assert_eq!(key("a/회의록_20261204.md"), key("a/회의록.md"));
        assert_eq!(key("a/보고서(3차 수정본 224백만 원).hwpx"), key("a/보고서(3차 수정본).hwpx"), "an amount names a version");
        assert_eq!(key("a/견적_3억원.xlsx"), key("a/견적.xlsx"));
        assert_eq!(key("a/보고서(3차 수정본)_Ⅲ장.hwp"), key("a/보고서.hwpx"), "a chapter part is part of the document");
        assert_eq!(key("a/보고서(3차 수정본)_표지~Ⅱ장.hwp"), key("a/보고서.hwpx"));
        assert_ne!(key("a/제1원칙.md"), key("a/제2원칙.md"), "a number inside a word is not an amount");
        assert_eq!(key("a/지난버전/2차수정본_261201_0650_되풀이줄이기전/보고서(2차 수정본).hwpx"), key("a/보고서(3차 수정본).hwpx"), "a kept snapshot is a version of the document above it");
        assert_eq!(key("a/지난버전/1차본_261112/보고서.docx"), key("a/보고서.hwpx"));
        assert_ne!(key("a/지난버전메모/보고서.hwp"), key("a/보고서.hwp"), "only a folder named 지난버전 keeps snapshots");
        assert_ne!(key("a/보고서.hwp"), key("b/보고서.hwp"), "another folder is another document");
        assert_ne!(key("a/S06_0.html"), key("a/S06_1.html"), "a part number is not a version");
        assert_ne!(key("a/최종.pdf"), key("a/초안.pdf"), "a name of version words only keeps its name");
    }

    #[test]
    fn a_document_number_joins_names_that_differ() {
        let number = Regex::new(r"SV\d{4}-\d{3}").unwrap();
        let key = |p| name_key(p, Some(&number));
        assert_eq!(
            key("r/[투자유치용] (SV2026-023_(주)엑손메드) 보고서_최종.hwp"),
            key("r/(SV2026-023_(주)엑손메드) 보고서_최종-직인 필요.pdf")
        );
        assert_ne!(key("r/(SV2026-023) 보고서.hwp"), key("r/(SV2026-022) 보고서.hwp"));
    }

    #[test]
    fn the_newest_editable_original_represents_its_family() {
        let shelf = originals(&[
            ("r/보고서_초안.hwp", 10),
            ("r/보고서_최종.pdf", 30),
            ("r/보고서_최종.hwp", 20),
            ("r/다른 문서.hwp", 5),
            ("src/IPHub.html", 1),
            ("src/IPHub.png", 1),
            ("src/IPHub.txt", 1),
            ("work/render.py", 1),
            ("work/render.ps1", 1),
            ("work/render_final.log", 1),
        ]);
        let groups = group(&shelf, &HashMap::new(), None);
        assert_eq!(
            groups,
            [
                vec!["r/보고서_최종.hwp", "r/보고서_초안.hwp", "r/보고서_최종.pdf"],
                vec!["src/IPHub.txt", "src/IPHub.html", "src/IPHub.png"],
            ]
        );
    }

    #[test]
    fn the_same_text_joins_originals_in_any_folder_and_a_short_text_joins_none() {
        let shelf = originals(&[("a/x.pdf", 1), ("b/copy of x.pdf", 2), ("c/one.pdf", 1), ("d/two.pdf", 1)]);
        let long = "본문 ".repeat(150);
        let texts: HashMap<String, String> = [
            ("a/x.pdf".to_owned(), long.clone()),
            ("b/copy of x.pdf".to_owned(), format!("  {long}\n")),
            ("c/one.pdf".to_owned(), "표지".to_owned()),
            ("d/two.pdf".to_owned(), "표지".to_owned()),
        ]
        .into();
        assert_eq!(group(&shelf, &texts, None), [vec!["b/copy of x.pdf", "a/x.pdf"]]);
    }

    #[test]
    fn a_second_grouping_replaces_the_last_one() {
        let data = tempfile::tempdir().unwrap();
        let first = json!({"families":[{"latest":"shelf:a/x.hwp","members":["shelf:a/x.hwp","shelf:a/x.pdf"]}]});
        save(data.path(), "k", &first).unwrap();
        let second = json!({"families":[{"latest":"shelf:a/y.hwpx","members":["shelf:a/y.hwpx","shelf:a/y.hwp"]}]});
        save(data.path(), "k", &second).expect("the librarian groups the shelf again on every round");
        let map = lookup_in(data.path(), "k");
        assert_eq!(map.get("shelf:a/y.hwp"), Some(&("shelf:a/y.hwpx".to_owned(), 2)));
        assert!(map.get("shelf:a/x.pdf").is_none());
    }

    #[test]
    fn a_searched_original_finds_its_family_from_the_last_grouping() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join("families").join("k.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"families":[{"latest":"shelf:a/x.hwp","members":["shelf:a/x.hwp","shelf:a/x.pdf"]}]}"#)
            .unwrap();
        let map = lookup_in(data.path(), "k");
        assert_eq!(map.get("shelf:a/x.pdf"), Some(&("shelf:a/x.hwp".to_owned(), 2)));
        assert!(lookup_in(data.path(), "other").is_empty());
    }
}
