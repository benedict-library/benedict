//! Local Markdown operations share the persisted version-one index with existing installations.
use chrono::{SecondsFormat, Utc};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use crate::index_store::{self, IndexEntry, IndexState, IndexedDoc};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::time::Instant;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

type Result<T> = std::result::Result<T, String>;

fn read_json(path: &Path) -> Result<Value> {
    serde_json::from_slice(&fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn relative(path: &Path) -> bool {
    !path.is_absolute() && !path.components().any(|p| p == Component::ParentDir)
}

pub(crate) struct Registry {
    pub(crate) path: PathBuf,
    pub(crate) rows: Map<String, Value>,
}

impl Registry {
    pub(crate) fn open(config: &Path) -> Result<Self> {
        let path = crate::files::real_path(config).map_err(|e| format!("{}: {e}", config.display()))?;
        let mut data = read_json(&path)?;
        let invalid = "registry requires version 1 and nonempty libraries object";
        if data["version"] != 1 {
            return Err(invalid.into());
        }
        let rows = data
            .get_mut("libraries")
            .and_then(Value::as_object_mut)
            .filter(|rows| !rows.is_empty())
            .ok_or(invalid)?;
        let rows = std::mem::take(rows);
        Ok(Self { path, rows })
    }

    // Room-backed registries and policy fields use the existing policy-aware implementation.
    pub(crate) fn simple(&self) -> Result<bool> {
        for (key, row) in &self.rows {
            let obj = row
                .as_object()
                .ok_or_else(|| format!("invalid library row: {key}"))?;
            if obj.keys().any(|k| !NATIVE_FIELDS.contains(&k.as_str())) {
                return Ok(false);
            }
            if (row["wiki_root"].as_str().unwrap_or("").is_empty() && !obj.contains_key("gate"))
                || ["central", "shelf_git", "shelf_passages"].iter().any(|f| obj.get(*f).is_some_and(|v| !v.is_boolean()))
                || (obj.contains_key("status")
                    && !matches!(row["status"].as_str(), Some("active" | "closed")))
            {
                return Err(format!("invalid library row: {key}"));
            }
            // A library in another container is reached through its gate and keeps its pages there.
            if let Some(gate) = obj.get("gate")
                && (gate.as_str().is_none_or(|s| s.trim().is_empty())
                    || obj.contains_key("wiki_root")
                    || obj.contains_key("shelf_root")
                    || obj.contains_key("shelves")
                    || row["central"] == true)
            {
                return Err(format!(
                    "a gate row names HOST:PORT, holds no wiki_root or shelf_root and is not central: {key}"
                ));
            }
            // A gate row may carry the pass its gate's owner issued (benedict gate pass add NAME).
            if let Some(token) = obj.get("token")
                && (!obj.contains_key("gate") || token.as_str().is_none_or(|s| s.trim().is_empty()))
            {
                return Err(format!("a token belongs to a gate row and is the pass's text: {key}"));
            }
            if let Some(dirs) = obj.get("dirs") {
                let dirs = dirs
                    .as_array()
                    .ok_or_else(|| format!("invalid dirs: {key}"))?;
                if !dirs.iter().all(|v| {
                    v.as_str()
                        .is_some_and(|s| !s.is_empty() && relative(Path::new(s)))
                }) {
                    return Err(format!(
                        "dirs must be relative paths inside wiki_root: {key}"
                    ));
                }
            }
            crate::sections::check(key, row)?;
            if let Some(maxd) = obj.get("maxd")
                && !maxd.as_f64().is_some_and(|d| (0.0..=2.0).contains(&d))
            {
                return Err(format!("maxd must be a vector distance from 0 to 2: {key}"));
            }
            if let Some(cards) = obj.get("cards")
                && !cards
                    .as_array()
                    .is_some_and(|l| l.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty())))
            {
                return Err(format!("cards must be a list of path prefixes: {key}"));
            }
            if let Some(reads) = obj.get("reads") {
                let reads = reads
                    .as_array()
                    .ok_or_else(|| format!("invalid reads: {key}"))?;
                for r in reads {
                    let other = r
                        .as_str()
                        .and_then(|r| self.rows.get(r))
                        .ok_or_else(|| format!("unknown library in reads: {key}"))?;
                    if r == key.as_str()
                        || other["central"] == true
                        || other["reads"]
                            .as_array()
                            .is_some_and(|back| back.iter().any(|v| v == key.as_str()))
                    {
                        return Err(format!(
                            "reads must go one way between distinct, non-central targets: {key}"
                        ));
                    }
                }
            }
        }
        Ok(true)
    }

    pub(crate) fn key<'a>(&'a self, name: Option<&'a str>) -> Result<&'a str> {
        if let Some(key) = name {
            return Ok(key);
        }
        let mut keys = self.rows.iter().filter(|(_, row)| row["central"] == true);
        match (keys.next(), keys.next()) {
            (Some((key, _)), None) => Ok(key),
            _ => Err("select --library, or configure exactly one central library".into()),
        }
    }

    /// The refusal for a key the registry does not have, with the keys it has and their names.
    pub(crate) fn unknown(&self, key: &str) -> String {
        let known: Vec<String> = self
            .rows
            .iter()
            .map(|(k, row)| match row["name"].as_str() {
                Some(name) => format!("{k} — {name}"),
                None => k.clone(),
            })
            .collect();
        format!("unknown library: {key}; libraries here: {}", known.join(", "))
    }

    pub(crate) fn root(&self, key: &str) -> Result<PathBuf> {
        let row = self
            .rows
            .get(key)
            .ok_or_else(|| self.unknown(key))?;
        if row["status"] == "closed" {
            return Err(format!("library is not active: {key}"));
        }
        let root = self
            .path
            .parent()
            .unwrap()
            .join(row["wiki_root"].as_str().ok_or("missing wiki_root")?);
        let root = crate::files::real_path(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        if !root.is_dir() {
            return Err("wiki_root is not a directory".into());
        }
        Ok(root)
    }

    /// The path prefixes the catalog rows of a search come from; none means every document.
    pub(crate) fn cards(&self, key: &str) -> Vec<&str> {
        self.rows[key]["cards"]
            .as_array()
            .map(|l| l.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }

    /// The library's shelf: its one folder (`shelf_root`) or its named folders (`shelves`, name → folder).
    pub(crate) fn shelf(&self, key: &str) -> Result<Option<crate::shelf::Shelf>> {
        let row = &self.rows[key];
        let folder = |v: &Value, field: &str| -> Result<PathBuf> {
            let path = v.as_str().filter(|s| !s.trim().is_empty()).ok_or(format!("invalid {field}"))?;
            Ok(self.path.parent().unwrap().join(path))
        };
        match (row.get("shelf_root"), row.get("shelves")) {
            (Some(_), Some(_)) => Err(format!("a library has shelf_root or shelves, not both: {key}")),
            (Some(root), None) => Ok(Some(crate::shelf::Shelf::Folder(folder(root, "shelf_root")?))),
            (None, Some(named)) => {
                let named = named.as_object().filter(|m| !m.is_empty()).ok_or("invalid shelves")?;
                let mut list = Vec::new();
                for (name, path) in named {
                    // A name is one folder name, as a mount at /shelf/<name> is.
                    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', '=', '\n']) {
                        return Err(format!("invalid shelf name: {name}"));
                    }
                    list.push((crate::shelf::compose_hangul(name), folder(path, "shelves")?));
                }
                Ok(Some(crate::shelf::Shelf::Named(list)))
            }
            (None, None) => Ok(None),
        }
    }

    /// The JSON index file of earlier releases; its lock file still serializes indexing.
    pub(crate) fn index_path(&self, key: &str) -> PathBuf {
        // Compatibility clients index wiki pages only. Keep their index separate
        // from a native index that holds shelf originals too.
        let kind = if self.rows[key].get("shelf_root").is_some() || self.rows[key].get("shelves").is_some() {
            "\0shelf"
        } else {
            ""
        };
        let hash = Sha256::digest(format!("{}\0{}{kind}", self.path.display(), key).as_bytes());
        self.path
            .parent()
            .unwrap()
            .join(".library-state")
            .join(format!("{:.16}-index.json", format!("{hash:x}")))
    }

    /// The wiki and shelf roots an index version is made for; the shelf root is empty without a shelf.
    pub(crate) fn roots(&self, key: &str) -> Result<(String, String)> {
        let root = self.root(key)?;
        let root = root.to_str().ok_or("wiki_root is not UTF-8")?.to_owned();
        let shelf = match self.shelf(key)? {
            Some(shelf) => shelf.text()?,
            None => String::new(),
        };
        Ok((root, shelf))
    }
}

pub fn simple(config: &Path) -> Result<bool> {
    Registry::open(config)?.simple()
}

/// The fields a library row may hold. Rows with other fields (room-backed registries) were served by the Python
/// compatibility adapter, which Benedict no longer starts.
const NATIVE_FIELDS: [&str; 18] = [
    "wiki_root", "shelf_root", "shelves", "shelf_git", "shelf_passages", "central", "name", "status", "reads", "dirs", "cards", "gate",
    "sections", "terms", "tools", "maxd", "token", "save_block",
];

/// The fields of a registry's rows that only the retired Python compatibility adapter understood, for the error
/// that names them.
pub fn adapter_fields(config: &Path) -> Vec<String> {
    let Some(rows) = fs::read_to_string(config)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v["libraries"].as_object().cloned())
    else {
        return Vec::new();
    };
    let mut fields: Vec<String> = rows
        .values()
        .filter_map(Value::as_object)
        .flat_map(|row| row.keys().cloned())
        .filter(|k| !NATIVE_FIELDS.contains(&k.as_str()))
        .collect();
    fields.sort();
    fields.dedup();
    fields
}

/// The libraries a librarian started without --library keeps: every active library of the registry whose pages
/// are here (not reached through a gate), the central one first, then by key; and whether there is a central one.
pub(crate) fn kept_here(config: &Path) -> Result<(Vec<String>, bool)> {
    let registry = Registry::open(config)?;
    registry.simple()?;
    let central = |key: &str| registry.rows[key]["central"] == true;
    let mut keys: Vec<String> = registry
        .rows
        .iter()
        .filter(|(_, row)| row["status"] != "closed" && row.get("gate").is_none())
        .map(|(key, _)| key.clone())
        .collect();
    keys.sort_by(|a, b| central(b).cmp(&central(a)).then(a.cmp(b)));
    if keys.is_empty() {
        return Err("no active library has its pages here; select --library".into());
    }
    let has_central = central(&keys[0]);
    Ok((keys, has_central))
}

pub fn selection(config: &Path, key: Option<&str>) -> Result<(String, PathBuf)> {
    let registry = Registry::open(config)?;
    registry.simple()?;
    let key = registry.key(key)?;
    Ok((key.to_string(), registry.root(key)?))
}

struct Alphabet {
    ranges: Vec<(u32, u32)>,
    folds: BTreeMap<char, String>,
}

fn alphabet() -> &'static Alphabet {
    // The historical on-disk index uses Python 3.11 str.casefold and re's Unicode \w.
    // Room search uses a separate bigram tokenizer; its tokens cannot query this index.
    static ALPHABET: OnceLock<Alphabet> = OnceLock::new();
    ALPHABET.get_or_init(|| {
        let mut ranges = Vec::new();
        let mut folds = BTreeMap::new();
        let hex = |s| u32::from_str_radix(s, 16).expect("bundled Unicode table");
        for line in include_str!("lexical_unicode.tsv")
            .lines()
            .filter(|s| !s.starts_with('#'))
        {
            let mut fields = line.split('\t');
            let kind = fields.next().unwrap();
            let cp = hex(fields.next().unwrap());
            let rest = fields.next().unwrap();
            match kind {
                "A" => ranges.push((cp, hex(rest))),
                "F" => {
                    folds.insert(
                        char::from_u32(cp).unwrap(),
                        rest.split(' ')
                            .map(|c| char::from_u32(hex(c)).unwrap())
                            .collect(),
                    );
                }
                _ => unreachable!("bundled Unicode table"),
            }
        }
        Alphabet { ranges, folds }
    })
}

pub fn casefold(text: &str) -> String {
    let alphabet = alphabet();
    let mut folded = String::with_capacity(text.len());
    for c in text.chars() {
        if let Some(v) = alphabet.folds.get(&c) {
            folded.push_str(v);
        } else {
            folded.push(c);
        }
    }
    folded
}

pub(crate) fn words(text: &str) -> impl Iterator<Item = String> {
    let alphabet = alphabet();
    let folded = casefold(text);
    let mut output = Vec::new();
    let mut token = String::new();
    for c in folded.chars() {
        let n = u32::from(c);
        let i = alphabet.ranges.partition_point(|(_, hi)| *hi < n);
        if c == '_' || alphabet.ranges.get(i).is_some_and(|(lo, _)| *lo <= n) {
            token.push(c);
        } else if !token.is_empty() {
            output.push(std::mem::take(&mut token));
        }
    }
    if !token.is_empty() {
        output.push(token);
    }
    output.into_iter()
}

/// A page's text as the library reads it: LF line ends, and without the byte order mark (U+FEFF) that Windows
/// editors write at the start of UTF-8, so the first heading is still the title.
fn normalize_newlines(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// A wiki page as the index reads it.
enum Page {
    Text(String),
    /// This account may not open it: it is skipped and named, not a reason to stop.
    Unreadable,
    /// Not a page of this wiki, or removed.
    Gone,
}

fn page_text(root: &Path, path: &Path) -> Result<Page> {
    let Ok(target) = crate::files::real_path(path) else {
        return Ok(Page::Gone);
    };
    if !target.starts_with(root) || !target.is_file() {
        return Ok(Page::Gone);
    }
    match fs::read(target) {
        Ok(bytes) => Ok(Page::Text(normalize_newlines(&String::from_utf8_lossy(&bytes)))),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Ok(Page::Unreadable),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Page::Gone),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Receives each document as (path, text), one at a time.
type Visit<'a> = dyn FnMut(String, String) -> Result<()> + 'a;

fn discover(
    root: &Path,
    dir: &Path,
    seen: &mut HashSet<String>,
    unreadable: &mut Vec<String>,
    visit: &mut Visit<'_>,
) -> Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    // A folder or page that another tool removes while the wiki is walked is left out: it is gone, so the
    // index should not hold it. Other errors name the path.
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let resolved = match crate::files::real_path(dir) {
        Ok(resolved) => resolved,
        Err(e) if gone(&e) => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    if !resolved.starts_with(root) {
        return Ok(());
    }
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(e) if gone(&e) => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    for entry in listing {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if kind.is_dir() {
            discover(root, &path, seen, unreadable, visit)?;
        } else if path.extension().is_some_and(|e| e == "md") {
            let relative = slash(path.strip_prefix(root).unwrap());
            if relative != "log.md" && !seen.contains(&relative) {
                match page_text(root, &path)? {
                    Page::Text(text) => {
                        seen.insert(relative.clone());
                        visit(relative, text)?;
                    }
                    Page::Unreadable => unreadable.push(relative),
                    Page::Gone => {}
                }
            }
        }
    }
    Ok(())
}

/// Each document of the library, wiki pages then shelf originals, read one at a time. Wiki pages
/// the account may not open are left out and their paths added to `unreadable`.
fn each_document(
    reg: &Registry,
    key: &str,
    root: &Path,
    unreadable: &mut Vec<String>,
    visit: &mut Visit<'_>,
) -> Result<()> {
    // A shelf original with the same text as a wiki page (a wiki folder also named as a shelf) is one
    // document: the wiki page stands for it, so it is not listed twice.
    let mut pages = HashSet::new();
    each_wiki_page(reg, key, root, unreadable, &mut |path, text| {
        pages.insert(Sha256::digest(text.as_bytes()));
        visit(path, text)
    })?;
    if let Some(shelf) = reg.shelf(key)? {
        let passages = crate::passage::pattern(&reg.rows[key])?;
        let mut original = |path: String, text: String| {
            if pages.contains(&Sha256::digest(text.as_bytes())) {
                return Ok(());
            }
            // A long original named by the pattern is also a document for each of its passages.
            if let Some(pattern) = &passages
                && pattern.is_match(path.strip_prefix("shelf:").unwrap_or(&path))
            {
                for (first, last) in crate::passage::split(&text) {
                    visit(crate::passage::key(&path, first, last), crate::passage::text(&path, &text, first, last))?;
                }
            }
            visit(path, text)
        };
        crate::shelf_git::documents(&reg.rows[key], &shelf, &mut original)?;
        crate::shelf_text::each(key, &mut original)?;
    }
    Ok(())
}

/// Each wiki page of the library, as `each_document` reads them, without the shelf.
fn each_wiki_page(
    reg: &Registry,
    key: &str,
    root: &Path,
    unreadable: &mut Vec<String>,
    visit: &mut Visit<'_>,
) -> Result<()> {
    let mut seen = HashSet::new();
    let Some(dirs) = reg.rows[key]["dirs"].as_array().filter(|l| !l.is_empty()) else {
        return discover(root, root, &mut seen, unreadable, visit);
    };
    for dir in dirs.iter().filter_map(Value::as_str) {
        let dir = Path::new(dir);
        if !dir.components().any(|c| matches!(c, Component::Normal(s) if s.to_string_lossy().starts_with('.'))) {
            discover(root, &root.join(dir), &mut seen, unreadable, visit)?;
        }
    }
    Ok(())
}

/// Evaluation opens real wiki files, even if a document changed since the last index.
pub struct EvaluationCorpus {
    registry: Registry,
    pub key: String,
    pub paths: Vec<String>,
}

impl EvaluationCorpus {
    pub fn open(config: &Path, key: Option<&str>) -> Result<Self> {
        let registry = Registry::open(config)?;
        if !registry.simple()? {
            return Err("registry requires the policy-aware evaluator".into());
        }
        let key = registry.key(key)?.to_owned();
        let mut paths = Vec::new();
        each_document(&registry, &key, &registry.root(&key)?, &mut Vec::new(), &mut |path, _| {
            paths.push(path);
            Ok(())
        })?;
        paths.sort();
        Ok(Self {
            registry,
            key,
            paths,
        })
    }
    pub fn search(&self, query: &str, top: usize) -> Result<Value> {
        search_one(&self.registry, &self.key, query, top, false, None)
    }
    /// The wiki pages `keep` accepts that changed most recently, newest first.
    pub(crate) fn recent(&self, most: usize, keep: &dyn Fn(&str) -> bool) -> Result<Vec<String>> {
        let root = self.registry.root(&self.key)?;
        let mut pages: Vec<(std::time::SystemTime, &String)> = self
            .paths
            .iter()
            .filter(|path| keep(path))
            .filter_map(|path| Some((fs::metadata(root.join(path)).ok()?.modified().ok()?, path)))
            .collect();
        pages.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        Ok(pages.into_iter().take(most).map(|(_, path)| path.clone()).collect())
    }
    /// Whether the library names the path prefixes of its catalog rows (`cards`), so agents choose from those rows.
    pub fn has_cards(&self) -> bool {
        !self.registry.cards(&self.key).is_empty()
    }
    pub fn read(&self, path: &str) -> Result<Value> {
        read(&self.registry, &self.key, path, None)
    }
}

/// A shelf original as the index holds it.
pub(crate) struct Original {
    pub path: String,
    pub title: String,
    pub hash: String,
}

/// Every wiki page with its text, and the shelf originals as the last index saw them. The shelf itself is not read: on a
/// network disk that took minutes for names the index already has. None when the library has no index yet.
pub(crate) fn each_page_beside_index(
    config: &Path,
    key: &str,
    visit: &mut dyn FnMut(String, String) -> Result<()>,
) -> Result<Option<Vec<Original>>> {
    let registry = Registry::open(config)?;
    let key = registry.key(Some(key))?.to_owned();
    if index_store::state(&key)?.is_none() {
        return Ok(None);
    }
    let mut titles = index_store::titles(&key)?;
    let originals = index_store::hashes(&key)?
        .into_iter()
        .filter(|(path, _)| path.starts_with("shelf:"))
        .map(|(path, hash)| Original { title: titles.remove(&path).unwrap_or_default(), path, hash })
        .collect();
    each_wiki_page(&registry, &key, &registry.root(&key)?, &mut Vec::new(), visit)?;
    Ok(Some(originals))
}

/// Every document of a library with its text: wiki pages by their path, shelf originals as `shelf:` paths.
pub(crate) fn each_page(config: &Path, key: &str, visit: &mut dyn FnMut(String, String) -> Result<()>) -> Result<()> {
    let registry = Registry::open(config)?;
    let key = registry.key(Some(key))?.to_owned();
    each_document(&registry, &key, &registry.root(&key)?, &mut Vec::new(), visit)
}

/// The catalog row, length and word counts of one document.
fn indexed(path: String, text: &str, hash: String) -> IndexedDoc {
    let mut counter = BTreeMap::new();
    for word in words(text) {
        *counter.entry(word).or_insert(0u64) += 1;
    }
    let title = title(text).unwrap_or(&path).replace('\0', "");
    IndexedDoc {
        title,
        summary: summary(text).replace('\0', ""),
        hash,
        length: counter.values().sum(),
        terms: counter.into_iter().collect(),
        path,
    }
}

/// A document's title: its first level-one heading outside code blocks, otherwise its front matter title. A line
/// that begins with `# ` inside a code block is a comment of the code, not a heading.
pub(crate) fn title(text: &str) -> Option<&str> {
    let mut front = None;
    let mut body = text;
    if let Some(rest) = text.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---")
    {
        front = rest[..end]
            .lines()
            .find_map(|l| l.strip_prefix("title:"))
            .map(|v| v.trim().trim_matches(['"', '\'']).trim())
            .filter(|v| !v.is_empty());
        body = &rest[end + 4..];
    }
    let mut code = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            code = !code;
        } else if !code && line.starts_with("# ") {
            return Some(line.trim_start_matches(['#', ' ']));
        }
    }
    front
}

/// How much of a summary a catalog row shows: about four lines of a terminal, so the three rows of a search
/// stay short beside the hits. Only the row is cut; the catalog ranks every word of the summary.
pub(crate) const SHOWN: usize = 300;

/// What a document is about: its front matter title and whole description, otherwise its first line. A long
/// description is kept whole, so the words at its end rank the catalog as its first words do.
fn summary(text: &str) -> String {
    let mut body = text;
    let mut parts = Vec::new();
    if let Some(rest) = text.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---")
    {
        for line in rest[..end].lines() {
            for key in ["title:", "description:"] {
                if let Some(value) = line.strip_prefix(key) {
                    let value = value.trim().trim_matches(['"', '\'']).trim();
                    if !value.is_empty() {
                        parts.push(value);
                    }
                }
            }
        }
        body = rest[end + 4..].split_once('\n').map_or("", |(_, after)| after);
    }
    if parts.is_empty() {
        body.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .chars()
            .take(SHOWN)
            .collect()
    } else {
        parts.join(" — ")
    }
}

/// How many documents the first part of a large change writes, and how many are held at most. A search leaves a record,
/// so it waits while the index is written: 32 pages written to an index of 90,420 documents took 0.2 to 1.8 seconds,
/// and searches went on between such parts. The next part is twice as large when this one took less than half of
/// `PART_TIME`, half as large when it took longer than all of it, and never smaller than the first: in a large index
/// most of the time of a small part is the reading of what the index has.
const PART: usize = 32;
const PART_MOST: usize = 2_000;
const PART_TIME: std::time::Duration = std::time::Duration::from_millis(500);

/// Locks of a library's index. "lock" is held for a whole full index, so two do not read at once; "write.lock" while
/// the index is written, so a save waits for a write and not for the reading before it.
fn index_lock(reg: &Registry, key: &str, extension: &str) -> Result<fs::File> {
    let path = reg.index_path(key).with_extension(extension);
    let parent = path.parent().unwrap();
    crate::files::no_link(parent)?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    crate::files::no_link(&path)?;
    crate::files::lock(&path)
}

/// The folders a library's row names, when it indexes only those.
fn row_dirs(reg: &Registry, key: &str) -> Option<Vec<PathBuf>> {
    let dirs = reg.rows[key]["dirs"].as_array().filter(|l| !l.is_empty())?;
    Some(dirs.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
}

/// Whether a path inside the wiki is one the index holds, as the walk over the wiki decides it.
fn is_page(relative: &Path, dirs: Option<&[PathBuf]>) -> bool {
    relative.extension().is_some_and(|e| e == "md")
        && relative != Path::new("log.md")
        && !relative.components().any(|c| matches!(c, Component::Normal(s) if s.to_string_lossy().starts_with('.')))
        && dirs.is_none_or(|dirs| dirs.iter().any(|dir| relative.starts_with(dir)))
}

pub(crate) fn hash_of(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn new_state(root: &str, shelf_root: &str, documents: u64) -> IndexState {
    IndexState {
        root: root.to_owned(),
        shelf_root: shelf_root.to_owned(),
        indexed_at: Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false),
        documents,
        vectors_at: String::new(),
    }
}

/// Bring what a full index read up to the wiki as it is now. A page saved while it was reading is in the index with its
/// new text already, and the older text must not replace it, nor a page written again be removed.
fn settle(
    root: &Path,
    dirs: Option<&[PathBuf]>,
    held: &mut Vec<IndexedDoc>,
    left: &mut HashMap<String, String>,
) -> Result<()> {
    let mut now = Vec::with_capacity(held.len());
    for doc in held.drain(..) {
        if doc.path.starts_with("shelf:") {
            now.push(doc);
            continue;
        }
        match page_text(root, &root.join(&doc.path))? {
            Page::Text(text) => {
                let hash = hash_of(&text);
                now.push(if hash == doc.hash { doc } else { indexed(doc.path, &text, hash) });
            }
            Page::Unreadable | Page::Gone => {
                left.insert(doc.path, doc.hash);
            }
        }
    }
    *held = now;
    let mut back = Vec::new();
    for path in left.keys().filter(|p| !p.starts_with("shelf:") && is_page(Path::new(p), dirs)) {
        if let Page::Text(text) = page_text(root, &root.join(path))? {
            back.push(indexed(path.clone(), &text, hash_of(&text)));
        }
    }
    for doc in back {
        left.remove(&doc.path);
        held.push(doc);
    }
    Ok(())
}

/// Write changed documents and drop those that are gone in one transaction, with the state `version` gives for the
/// number of documents there are then and whether any of them changed. Without a state nothing is written. The caller
/// holds "write.lock".
fn write_part(
    root: &Path,
    dirs: Option<&[PathBuf]>,
    key: &str,
    held: &mut Vec<IndexedDoc>,
    gone: &mut HashMap<String, String>,
    version: impl FnOnce(u64, bool) -> Option<IndexState>,
) -> Result<(Option<IndexState>, u64, u64)> {
    settle(root, dirs, held, gone)?;
    let mut paths: HashSet<String> = index_store::hashes(key)?.into_keys().collect();
    gone.retain(|path, _| paths.remove(path));
    paths.extend(held.iter().map(|doc| doc.path.clone()));
    let (wrote, dropped) = (held.len() as u64, gone.len() as u64);
    let Some(state) = version(paths.len() as u64, wrote + dropped > 0) else {
        return Ok((None, 0, 0));
    };
    let state = index_store::write(key, false, &mut |sink| {
        for doc in held.drain(..) {
            sink(IndexEntry::Document(doc))?;
        }
        for (path, _) in gone.drain() {
            sink(IndexEntry::Removed(path))?;
        }
        Ok(Some(state.clone()))
    })?;
    Ok((state, wrote, dropped))
}

/// Index the library into the database. Only documents whose text changed are written again and documents that are gone
/// are removed, a large change in parts; the new version is set with the last part. No transaction is open while
/// documents are read, except for a first index, so the room can record searches meanwhile.
fn build_index(reg: &Registry, key: &str) -> Result<Value> {
    let started = Instant::now();
    let _lock = index_lock(reg, key, "lock")?;
    let root = reg.root(key)?;
    let (root_text, shelf_text) = reg.roots(key)?;
    let previous = index_store::state(key)?;
    // Only a first index starts empty. Documents are known by their path inside the library, so a library whose
    // folders are reached by another path (moved out of a container, a disk mounted elsewhere) keeps what it has and
    // writes again only the documents whose text changed; the new paths are set with the new version.
    let reset = previous.is_none();
    let moved = previous.as_ref().is_some_and(|s| s.root != root_text || s.shelf_root != shelf_text);
    let known = if reset {
        HashMap::new()
    } else {
        index_store::hashes(key)?
    };
    // A document whose title reads differently now is written again, so a library indexed by an earlier release
    // takes the current titles without its text changing.
    let titles = if reset { HashMap::new() } else { index_store::titles(key)? };
    let stale = |path: &str, text: &str| {
        titles.get(path).is_some_and(|t| *t != title(text).unwrap_or(path).replace('\0', ""))
    };
    let dirs = row_dirs(reg, key);
    let (mut changed, mut removed) = (0u64, 0u64);
    let mut unreadable = Vec::new();
    // Parts are no version of their own: the last one is. While this file is there, some were written and the version
    // was not, so the next index is a new version also when it finds nothing more to write.
    let parts = reg.index_path(key).with_extension("parts");
    crate::files::no_link(&parts)?;
    let unfinished = parts.exists();
    let written = if reset {
        let _write = index_lock(reg, key, "write.lock")?;
        index_store::write(key, reset, &mut |sink| {
            unreadable.clear();
            changed = 0;
            each_document(reg, key, &root, &mut unreadable, &mut |path, text| {
                changed += 1;
                let hash = hash_of(&text);
                sink(IndexEntry::Document(indexed(path, &text, hash)))
            })?;
            Ok(Some(new_state(&root_text, &shelf_text, changed)))
        })?
    } else {
        // Nothing is held for others while documents are read, since the shelf can be on a slow disk. What changed is
        // written a part at a time as it is found; what is gone is known when everything is read.
        let (mut held, mut left) = (Vec::new(), known);
        let size = std::cell::Cell::new(PART);
        let mut part = |held: &mut Vec<IndexedDoc>, gone: &mut HashMap<String, String>| -> Result<()> {
            let took = {
                let _write = index_lock(reg, key, "write.lock")?;
                let started = Instant::now();
                fs::write(&parts, "").map_err(|e| format!("{}: {e}", parts.display()))?;
                let now = index_store::state(key)?.ok_or("index state missing; rebuild index")?;
                let (_, wrote, dropped) =
                    write_part(&root, dirs.as_deref(), key, held, gone, |documents, _| Some(IndexState { documents, ..now }))?;
                (changed, removed) = (changed + wrote, removed + dropped);
                started.elapsed()
            };
            if took < PART_TIME / 2 {
                size.set((size.get() * 2).min(PART_MOST));
            } else if took > PART_TIME {
                size.set((size.get() / 2).max(PART));
            }
            // Those who waited have as long as the part took.
            std::thread::sleep(took);
            Ok(())
        };
        each_document(reg, key, &root, &mut unreadable, &mut |path, text| {
            let hash = hash_of(&text);
            if left.remove(&path).as_deref() != Some(hash.as_str()) || stale(&path, &text) {
                if held.len() >= size.get() {
                    part(&mut held, &mut HashMap::new())?;
                }
                held.push(indexed(path, &text, hash));
            }
            Ok(())
        })?;
        while left.len() > size.get() {
            let some: Vec<String> = left.keys().take(size.get()).cloned().collect();
            let mut gone = some.into_iter().filter_map(|path| left.remove_entry(&path)).collect();
            part(&mut Vec::new(), &mut gone)?;
        }
        let new = moved || unfinished || changed + removed > 0;
        let _write = index_lock(reg, key, "write.lock")?;
        let (state, wrote, dropped) = write_part(&root, dirs.as_deref(), key, &mut held, &mut left, |documents, any| {
            (new || any).then(|| new_state(&root_text, &shelf_text, documents))
        })?;
        (changed, removed) = (changed + wrote, removed + dropped);
        state
    };
    match fs::remove_file(&parts) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", parts.display())),
        _ => {}
    }
    let state = match written {
        Some(state) => state,
        None => index_store::state(key)?.ok_or("index state missing; rebuild index")?,
    };
    let (catalog, vocabulary) = index_store::counts(key)?;
    let mut report = json!({"library":key,"documents":state.documents,"engine":"lexical-bm25","persistent":true,
        "indexed_at":state.indexed_at,"changed":changed,"removed":removed,"catalog":catalog,
        "words":vocabulary,"seconds":(started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0});
    if !unreadable.is_empty() {
        unreadable.sort();
        report["unreadable"] = json!({"count":unreadable.len(),
            "first":unreadable.iter().take(10).collect::<Vec<_>>()});
    }
    Ok(report)
}

pub fn index(config: &Path, key: &str) -> Result<Value> {
    let reg = Registry::open(config)?;
    if !reg.simple()? {
        return Err("registry requires the policy-aware indexer".into());
    }
    build_index(&reg, key)
}

/// A mark of the wiki's folders: each folder's path and modified time. Adding, removing or renaming a page
/// changes the time of the folder that holds it, so the mark changes without one page being read.
pub(crate) fn folders(config: &Path, key: &str) -> Result<[u8; 32]> {
    let reg = Registry::open(config)?;
    let (root, mut hash) = (reg.root(key)?, Sha256::new());
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let modified = fs::metadata(&dir)
            .and_then(|m| m.modified())
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let nanos = modified.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        hash.update(dir.strip_prefix(&root).unwrap_or(&dir).to_string_lossy().as_bytes());
        hash.update([0]);
        hash.update(nanos.to_le_bytes());
        let mut children = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                children.push(entry.path());
            }
        }
        children.sort();
        stack.extend(children.into_iter().rev());
    }
    crate::shelf_git::mark(&reg.rows[key], reg.shelf(key)?.as_ref(), &mut hash)?;
    Ok(hash.finalize().into())
}

/// A wiki path as the index and agents write it: with "/" on every system, so a page has one name.
pub(crate) fn slash(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

/// Index the pages just written, so a save does not read the whole wiki and shelf again. The room service reads the
/// index itself. A library without an index yet, or whose folders moved, is indexed whole.
pub fn refresh(config: &Path, key: &str, pages: &[PathBuf]) -> Result<()> {
    let reg = Registry::open(config)?;
    if !reg.simple()? || !index_pages(&reg, key, pages)? {
        index(config, key)?;
    }
    Ok(())
}

/// Index the wiki pages that changed, without reading the shelf: a page written in the wiki says nothing about the
/// shelf, and a shelf on a network disk took most of an hour to read for a few pages. None when the library needs a
/// whole index: it has none yet, its folders moved, or a change may be in the shelf it is watched with.
pub(crate) fn index_wiki(config: &Path, key: &str) -> Result<Option<Value>> {
    let started = Instant::now();
    let reg = Registry::open(config)?;
    if !reg.simple()? || reg.rows[key]["shelf_passages"] == true || index_store::state(key)?.is_none() {
        return Ok(None);
    }
    let root = reg.root(key)?;
    let mut gone = index_store::hashes(key)?;
    gone.retain(|path, _| !path.starts_with("shelf:"));
    let (mut changed, mut unreadable, mut pages) = (Vec::new(), Vec::new(), 0u64);
    each_wiki_page(&reg, key, &root, &mut unreadable, &mut |path, text| {
        pages += 1;
        if gone.remove(&path).as_deref() != Some(hash_of(&text).as_str()) {
            changed.push(root.join(&path));
        }
        Ok(())
    })?;
    // A page that cannot be opened now is not gone.
    unreadable.iter().for_each(|path| drop(gone.remove(path)));
    let removed = gone.len();
    let wrote = changed.len();
    changed.extend(gone.into_keys().map(|path| root.join(path)));
    if !changed.is_empty() && !index_pages(&reg, key, &changed)? {
        return Ok(None);
    }
    Ok(Some(json!({"library":key,"scope":"wiki","pages":pages,"changed":wrote,"removed":removed,
        "seconds":(started.elapsed().as_secs_f64()*1000.0).round()/1000.0})))
}

/// Whether the index could take the pages alone.
fn index_pages(reg: &Registry, key: &str, pages: &[PathBuf]) -> Result<bool> {
    let root = reg.root(key)?;
    let (root_text, shelf_text) = reg.roots(key)?;
    let dirs = row_dirs(reg, key);
    let mut wanted = Vec::new();
    for page in pages {
        let Ok(relative) = page.strip_prefix(&root) else {
            return Ok(false);
        };
        if is_page(relative, dirs.as_deref()) {
            wanted.push((slash(relative), page));
        }
    }
    let _write = index_lock(reg, key, "write.lock")?;
    if index_store::state(key)?.is_none_or(|s| s.root != root_text || s.shelf_root != shelf_text) {
        return Ok(false);
    }
    let mut known = index_store::hashes(key)?;
    let (mut documents, mut removed) = (Vec::new(), HashSet::new());
    for (relative, page) in wanted {
        let Page::Text(text) = page_text(&root, page)? else {
            if known.remove(&relative).is_some() {
                removed.insert(relative);
            }
            continue;
        };
        let hash = hash_of(&text);
        // The page stands for a shelf original with the same text, and for that original's passages.
        let same: Vec<String> =
            known.iter().filter(|(p, h)| p.starts_with("shelf:") && **h == hash).map(|(p, _)| p.clone()).collect();
        for original in same {
            let passages = format!("{original}#L");
            known.retain(|path, _| {
                let gone = *path == original || path.starts_with(&passages);
                if gone {
                    removed.insert(path.clone());
                }
                !gone
            });
        }
        if known.insert(relative.clone(), hash.clone()).as_deref() != Some(hash.as_str()) {
            documents.push(indexed(relative, &text, hash));
        }
    }
    if documents.is_empty() && removed.is_empty() {
        return Ok(true);
    }
    index_store::write(key, false, &mut |sink| {
        for path in removed.drain() {
            sink(IndexEntry::Removed(path))?;
        }
        for doc in documents.drain(..) {
            sink(IndexEntry::Document(doc))?;
        }
        Ok(Some(new_state(&root_text, &shelf_text, known.len() as u64)))
    })?;
    Ok(true)
}

/// Take an original that is no longer on the shelf out of the index, so a search does not show a file that cannot be
/// opened. One the index never held is an error: `why` says what the reading met.
fn drop_original(reg: &Registry, key: &str, name: &str, started: Instant, why: String) -> Result<Value> {
    let name = crate::shelf::compose_hangul(name);
    let path = format!("shelf:{name}");
    let passages = format!("{path}#L");
    let _write = index_lock(reg, key, "write.lock")?;
    let state = index_store::state(key)?.ok_or("index the library first: benedict index")?;
    let mut known = index_store::hashes(key)?;
    let before = known.len();
    let mut removed: Vec<String> = known.keys().filter(|p| **p == path || p.starts_with(&passages)).cloned().collect();
    if removed.is_empty() {
        return Err(why);
    }
    known.retain(|p, _| *p != path && !p.starts_with(&passages));
    crate::shelf_text::forget_one(key, &name)?;
    index_store::write(key, false, &mut |sink| {
        for path in removed.drain(..) {
            sink(IndexEntry::Removed(path))?;
        }
        Ok(Some(new_state(&state.root, &state.shelf_root, known.len() as u64)))
    })?;
    Ok(json!({"library":key,"scope":"original","path":path,"status":"gone","changed":before != known.len(),
        "seconds":(started.elapsed().as_secs_f64()*1000.0).round()/1000.0}))
}

/// Index one shelf original that was just written, without a walk over the wiki and the shelf: on a network disk that
/// walk took minutes, and an original waited up to a day for it. It is listed under the same path a full index gives it,
/// so it is never there twice.
fn index_original(reg: &Registry, key: &str, name: &str) -> Result<Value> {
    let started = Instant::now();
    let shelf = reg.shelf(key)?.ok_or("the library has no shelf")?;
    let name = name.strip_prefix("shelf:").unwrap_or(name);
    let (name, status) = match crate::shelf_text::read_one(&shelf, key, name) {
        Ok(read) => read,
        Err(e) => return if crate::shelf::gone(&shelf, name) { drop_original(reg, key, name, started, e) } else { Err(e) },
    };
    let path = format!("shelf:{name}");
    let text = crate::shelf_text::text(&shelf, key, &name)?;
    let mut documents = Vec::new();
    if let Some(pattern) = crate::passage::pattern(&reg.rows[key])?
        && pattern.is_match(&name)
    {
        for (first, last) in crate::passage::split(&text) {
            documents.push((crate::passage::key(&path, first, last), crate::passage::text(&path, &text, first, last)));
        }
    }
    documents.push((path.clone(), text));
    let (root_text, shelf_text) = reg.roots(key)?;
    let _write = index_lock(reg, key, "write.lock")?;
    if index_store::state(key)?.is_none_or(|s| s.root != root_text || s.shelf_root != shelf_text) {
        return Err("index the library first: benedict index".into());
    }
    let mut known = index_store::hashes(key)?;
    let whole = hash_of(&documents[documents.len() - 1].1);
    // A wiki page with the same text stands for the original.
    let stands = known.iter().any(|(p, h)| !p.starts_with("shelf:") && *h == whole);
    let (passages, mut removed) = (format!("{path}#L"), Vec::new());
    known.retain(|p, _| {
        let old = (*p == path || p.starts_with(&passages)) && (stands || !documents.iter().any(|(d, _)| d == p));
        if old {
            removed.push(p.clone());
        }
        !old
    });
    let mut wrote = Vec::new();
    if !stands {
        for (path, text) in documents {
            let hash = hash_of(&text);
            if known.insert(path.clone(), hash.clone()).as_deref() != Some(hash.as_str()) {
                wrote.push(indexed(path, &text, hash));
            }
        }
    }
    let changed = !(wrote.is_empty() && removed.is_empty());
    if changed {
        index_store::write(key, false, &mut |sink| {
            for path in removed.drain(..) {
                sink(IndexEntry::Removed(path))?;
            }
            for doc in wrote.drain(..) {
                sink(IndexEntry::Document(doc))?;
            }
            Ok(Some(new_state(&root_text, &shelf_text, known.len() as u64)))
        })?;
    }
    Ok(json!({"library":key,"scope":"original","path":path,"status":status,"changed":changed,
        "seconds":(started.elapsed().as_secs_f64()*1000.0).round()/1000.0}))
}

/// One library's hits, from the search room that holds its index in memory. Without the room
/// nothing is searched: reading the files here instead would hide that the room is not running.
/// The gate of a library that runs in another container, from its registry row: its address and the pass to show.
fn gate<'a>(reg: &'a Registry, key: &'a str) -> Option<Gate<'a>> {
    let row = reg.rows.get(key)?;
    Some(Gate { key, address: row.get("gate")?.as_str()?, token: row.get("token").and_then(Value::as_str) })
}

#[derive(Clone, Copy)]
struct Gate<'a> {
    key: &'a str,
    address: &'a str,
    token: Option<&'a str>,
}

/// Who waits for a gate's answer: a caller that asked that library, as long as the gate works on it (the gate itself
/// stops a command that takes too long); or a search that reads the library beside its own, no longer than that library
/// took before (`waits`; LIBRARY_GATE_TIMEOUT, whole seconds, sets it), so one that hangs does not hold the hits.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Wait {
    Asked,
    Beside,
}

/// The shelf families of a library that runs in another container, asked through its gate; None for a library here.
pub(crate) fn families_at_gate(config: &Path, key: Option<&str>) -> Result<Option<Value>> {
    let reg = Registry::open(config)?;
    let name = reg.key(key)?;
    match gate(&reg, name) {
        Some(g) => through_gate(g, "families", Vec::new(), Wait::Asked).map(Some),
        None => Ok(None),
    }
}

/// A command for a library that runs in another container (`benedict gate send KEY NAME …`), sent through its gate
/// as the being the client's signer (LIBRARY_GATE_SIGN_CMD) proves, or with the pass; None for a library here.
pub(crate) fn send_at_gate(config: &Path, key: &str, cmd: &str, args: Vec<String>) -> Result<Option<Value>> {
    let reg = Registry::open(config)?;
    match gate(&reg, key) {
        Some(g) => through_gate(g, cmd, args, Wait::Asked).map(Some),
        None => Ok(None),
    }
}

/// Whether the library named `key` is reached through a gate.
pub(crate) fn send_at_gate_known(config: &Path, key: &str) -> Result<bool> {
    Ok(gate(&Registry::open(config)?, key).is_some())
}

fn read_args(path: &str, pages: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = pages.map(|p| vec!["--pages".into(), p.into()]).unwrap_or_default();
    args.push(path.into());
    args
}

/// Search one library: here through the search room, or through the gate of its own container. With `vector`
/// the room also returns the question's vector (`query_vector`) when it made one.
pub(crate) fn search_in(
    reg: &Registry,
    key: &str,
    query: &str,
    top: usize,
    wait: Wait,
    vector: bool,
    given: Option<&crate::embed::Given>,
) -> Result<Value> {
    match gate(reg, key) {
        Some(g) => {
            let plain = vec!["--top".to_owned(), top.to_string(), query.to_owned()];
            // The question's vector goes along when it fits the gate's request. A gate of an older Benedict
            // refuses the option it does not know, in its own words or, older still, in the words of the command it
            // passed it to; it is asked again without it, and embeds the question itself.
            let carried = given.map(|(model, v)| crate::embed::carry(model, v)).filter(|c| c.len() <= CARRIED_MAX);
            let Some(carried) = carried else { return through_gate(g, "search", plain, wait) };
            let mut args = plain.clone();
            args.splice(2..2, ["--vector".to_owned(), carried]);
            match through_gate(g, "search", args, wait) {
                Err(e) if refused_vector(&e) => through_gate(g, "search", plain, wait),
                found => found,
            }
        }
        None => search_one(reg, key, query, top, vector, given),
    }
}

/// Whether a gate's error says it does not know `--vector`.
fn refused_vector(error: &str) -> bool {
    ["option --vector is not available here", "unrecognized option: --vector"].iter().any(|w| error.contains(w))
}

/// The longest carried vector a gate request takes beside the query (the gate reads 16 KiB a request): 12 KiB of hex
/// holds 1,536 dimensions.
const CARRIED_MAX: usize = 12 * 1024;

/// The question's vector from this library's room, made once for a central search and every library it reads.
/// Nothing when the room has no embedding server or it does not answer: each library then embeds the question itself.
fn question_vector(query: &str) -> Option<crate::embed::Given> {
    let socket = crate::rooms::socket_path()?;
    let project = crate::records::project().ok()?;
    let found = crate::rooms::request(&socket, json!({"op":"embed","project":project,"query":query})).ok()?;
    let vector: Vec<f32> = found["vector"].as_array()?.iter().filter_map(Value::as_f64).map(|x| x as f32).collect();
    Some((found["model"].as_str()?.to_owned(), vector)).filter(|(_, v)| !v.is_empty())
}

/// One request to a library's gate (docs/gate.md): one JSON line out, one JSON line back.
fn through_gate(gate: Gate, cmd: &str, args: Vec<String>, wait: Wait) -> Result<Value> {
    // A search beside other libraries is given up when its gate is gone (`alive`); what was asked of that library itself
    // is waited for until the gate answers or closes the connection. The operator's setting puts a time in its place.
    let wait = match wait {
        Wait::Asked => Until::Closed,
        Wait::Beside => crate::waits::set("LIBRARY_GATE_TIMEOUT")?.map_or(Until::Gone, Until::Passed),
    };
    let mut request = json!({"cmd":cmd,"args":args});
    // A signer the operator names (LIBRARY_GATE_SIGN_CMD) may prove a being for this request instead of the pass:
    // what it answers goes beside the request; with no signer, or no answer from it, the pass is shown. Without a
    // pass the agent proves itself with its own key (LIBRARY_AGENT, else this computer's name), made on first use.
    match signed(gate.key, cmd, &request["args"]) {
        Some(fields) => {
            for (k, v) in fields {
                request[k] = v;
            }
        }
        None => match gate.token {
            Some(token) => request["token"] = json!(token),
            // A gate that gives no challenge takes passes only, and its own answer says so.
            None => {
                // What the agent keeps through such a gate goes with its name alone, so the record there says who kept it.
                let nonce = exchange(gate.address, &json!({"cmd":"nonce"}), wait).ok();
                let name = crate::gate::agent_name();
                if let Some(nonce) = nonce.and_then(|v| v["nonce"].as_str().map(str::to_owned)) {
                    let key = crate::gate::own_key(&name)?;
                    request["signed"] = crate::gate::sign(&name, &key, &nonce, cmd, &request["args"]);
                } else if matches!(cmd, "save" | "work" | "task") {
                    request["agent"] = json!(name);
                }
            }
        },
    }
    exchange(gate.address, &request, wait)
}

/// How long a gate's answer is waited for.
#[derive(Clone, Copy)]
enum Until {
    /// Until the gate answers or closes the connection.
    Closed,
    /// While the gate is alive.
    Gone,
    /// The time the operator set.
    Passed(std::time::Duration),
}

/// Opening a connection to a host that is there takes milliseconds; one that is off would hold the caller for minutes.
const CONNECT: std::time::Duration = std::time::Duration::from_secs(3);

/// One JSON line to a gate and its one JSON line back; an answer that is an error comes back as one.
fn exchange(address: &str, request: &Value, wait: Until) -> Result<Value> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    let fail = |e: &dyn std::fmt::Display| format!("gate {address}: {e}");
    let target = address
        .to_socket_addrs()
        .map_err(|e| fail(&e))?
        .next()
        .ok_or_else(|| fail(&"no address"))?;
    let (open, silence) = match wait {
        Until::Closed => (CONNECT, None),
        Until::Gone => (CONNECT, Some(crate::alive::BEAT)),
        Until::Passed(w) => (w.min(CONNECT), Some(w)),
    };
    let stream = TcpStream::connect_timeout(&target, open).map_err(|e| fail(&e))?;
    stream.set_read_timeout(silence).map_err(|e| fail(&e))?;
    writeln!(&stream, "{request}").map_err(|e| fail(&e))?;
    let mut line = String::new();
    let read = if let Until::Gone = wait {
        // A gate answers a challenge at once, whatever else it does and in every version.
        let alive = || crate::alive::answers(&target, "{\"cmd\":\"nonce\"}\n");
        BufReader::new(crate::alive::Patient::new(&stream, alive)).read_line(&mut line)
    } else {
        BufReader::new(&stream).read_line(&mut line)
    };
    read.map_err(|e| match (e.kind(), wait) {
        // A read timeout shows as WouldBlock on Unix and TimedOut on Windows: say how long it was waited for.
        (std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut, Until::Passed(w)) => fail(&format!(
            "did not answer within {} s (LIBRARY_GATE_TIMEOUT sets how long a central search waits)",
            w.as_secs_f64().ceil()
        )),
        _ => fail(&e),
    })?;
    let value: Value = serde_json::from_str(line.trim()).map_err(|_| fail(&"no JSON answer"))?;
    if let Some(e) = value["error"].as_str() {
        return Err(fail(&e));
    }
    Ok(value)
}

/// What the operator's signer (LIBRARY_GATE_SIGN_CMD) adds to one request for KEY's gate: it reads
/// `{"library","cmd","args"}` on standard input and prints one JSON object of fields; nothing when it has none.
fn signed(key: &str, cmd: &str, args: &Value) -> Option<serde_json::Map<String, Value>> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let command = std::env::var("LIBRARY_GATE_SIGN_CMD").ok().filter(|c| !c.trim().is_empty())?;
    let mut child = Command::new("sh").args(["-c", &command]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(json!({"library": key, "cmd": cmd, "args": args}).to_string().as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    let fields = String::from_utf8_lossy(&out.stdout).lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok())?;
    fields.as_object().filter(|m| !m.is_empty()).cloned()
}

fn search_one(
    reg: &Registry,
    key: &str,
    query: &str,
    top: usize,
    vector: bool,
    given: Option<&crate::embed::Given>,
) -> Result<Value> {
    if words(query).next().is_none() {
        return Err("query must contain a word".into());
    }
    let socket =
        crate::rooms::socket_path().ok_or("search room not running: set LIBRARY_ROOM_SOCKET")?;
    let mut message = json!({"op":"search","project":crate::records::project()?,"config":reg.path,
           "library":key,"query":query,"top":top,"vector":vector});
    if let Some((model, v)) = given {
        message["query_model"] = json!(model);
        message["query_vector"] = json!(v);
    }
    crate::rooms::request(&socket, message)
    .map_err(|e| match e.strip_prefix(crate::rooms::NOT_RUNNING) {
        Some(rest) => format!("search room not running{rest}"),
        None => e,
    })
}

pub(crate) fn hangul(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

/// A word in the text often carries an ending: "반품하려면" and "반품은" for "반품", "returned" for "return". The search
/// counts every indexed word that begins with the returned part. For a query word of two or more Hangul syllables it is
/// the longest leading part of at least two syllables that begins some indexed word; for another word of four or more
/// characters it is the word itself. Shorter words match only whole words. `first_from` gives the first indexed word
/// at or after a part, in sorted order.
pub(crate) fn stem<'a>(word: &str, first_from: &dyn Fn(&str) -> Option<&'a str>) -> Option<&'a str> {
    let length = word.chars().count();
    let ends: Vec<usize> = if length >= 2 && word.chars().all(hangul) {
        word.char_indices()
            .map(|(i, _)| i)
            .skip(2)
            .chain([word.len()])
            .collect()
    } else if length >= 4 {
        vec![word.len()]
    } else {
        return None;
    };
    ends.iter().rev().find_map(|&end| {
        let part = &word[..end];
        let next = first_from(part)?;
        next.starts_with(part).then(|| &next[..end])
    })
}

pub(crate) fn read(reg: &Registry, key: &str, path: &str, pages: Option<&str>) -> Result<Value> {
    let root = reg.root(key)?;
    if let Some(name) = path.strip_prefix("shelf:") {
        let shelf = reg
            .shelf(key)?
            .ok_or("no shelf configured for the selected library")?;
        if let Some((original, first, last)) = crate::passage::parse(name) {
            let text = crate::shelf_text::text(&shelf, key, name)?;
            let sha256 = format!("{:x}", Sha256::digest(text.as_bytes()));
            return Ok(json!({"library":key, "path":path, "original":format!("shelf:{original}"),
                "lines":format!("{first}-{last}"), "text":text, "sha256":sha256}));
        }
        return Ok(match crate::shelf::open_original(&shelf, name)? {
            crate::shelf::Original::Text(text, sha256) => {
                json!({"library":key, "path":path, "text":text, "sha256":sha256})
            }
            // An identity paper is a person's to open: whatever pages are asked for, an agent gets its name.
            crate::shelf::Original::Binary(bytes, sha256)
                if crate::shelf_text::private_of(&reg.path)?.is_some_and(|p| p.closes(&crate::shelf::compose_hangul(name))) =>
            {
                json!({"library":key, "path":path, "binary":true, "closed":true, "bytes":bytes.len(), "sha256":sha256,
                    "note":"Kept by name only: no pages of this original are read (LIBRARY_SHELF_CLOSED). A person opens it from the shelf."})
            }
            crate::shelf::Original::Binary(bytes, sha256) => {
                let converted = match pages {
                    Some(p) => crate::shelf::convert(&bytes, name, p)?.map(|text| (p, text)),
                    None => None,
                };
                match converted {
                    Some((p, text)) => json!({
                        "library":key, "path":path, "pages":p, "text":text, "sha256":sha256
                    }),
                    None => json!({
                        "library":key, "path":path, "binary":true, "bytes":bytes.len(), "sha256":sha256,
                        "note": if std::env::var_os("BENEDICT_KORDOC").is_some() || std::env::var_os("BENEDICT_READER").is_some() {
                            format!("Not a text original. Read part of it with --pages, e.g. --pages 1-3 (at most {} pages).", crate::shelf::MAX_PAGES)
                        } else {
                            "Not a text original. Open this file from the shelf directly.".to_string()
                        }
                    }),
                }
            }
        });
    }
    let path = Path::new(path);
    if !relative(path) {
        return Err("path must be relative and remain inside the selected library".into());
    }
    let target = crate::files::real_path(root.join(path)).map_err(|e| e.to_string())?;
    let rel = target
        .strip_prefix(&root)
        .map_err(|_| "symlink escapes selected library")?;
    if target.extension().is_none_or(|s| s != "md") {
        return Err("read accepts Markdown documents only".into());
    }
    let text = fs::read_to_string(&target).map_err(|e| e.to_string())?;
    Ok(
        json!({"library":key,"path":slash(rel),"text":normalize_newlines(&text),"sha256":format!("{:x}",Sha256::digest(text.as_bytes()))}),
    )
}

/// Validate native paths while preserving external URLs, identifiers, and legacy free-form references.
/// A reference that is only a file name (no folder, no library prefix) is looked for at the wiki's top, then in
/// queries, entities and concepts, and kept as the path it was found at; the list is then checked as `verify_references` does.
pub fn resolve_references(config: &Path, key: &str, references: &str) -> Result<String> {
    let reg = Registry::open(config)?;
    let mut kept = Vec::new();
    for item in references.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if item.contains('/') || item.contains(':') || !item.ends_with(".md") {
            kept.push(item.to_owned());
            continue;
        }
        // A page at the wiki's top keeps its name; otherwise the folders, in this order.
        let found = std::iter::once(item.to_owned())
            .chain(["queries", "entities", "concepts"].iter().map(|dir| format!("{dir}/{item}")))
            .find(|path| read(&reg, key, path, None).is_ok());
        kept.push(found.ok_or_else(|| format!("invalid local evidence: {item} is not at the top or in queries, entities or concepts"))?);
    }
    let joined = kept.join(", ");
    verify_references(config, key, &joined)?;
    Ok(joined)
}

pub fn verify_references(config: &Path, key: &str, references: &str) -> Result<()> {
    let reg = Registry::open(config)?;
    for line in references.lines() {
        let line = line.trim();
        // Comma + space is the legacy list separator. Keep a filename that
        // contains a comma as one item when the complete path exists.
        let candidates: Vec<_> = if line.contains(", ") && read(&reg, key, line, None).is_err() {
            line.split(", ").map(str::trim).collect()
        } else {
            vec![line]
        };
        for value in candidates {
            // KEY:PATH cites an original of the library KEY: this library itself or one it reads, read there
            // (through its gate when it runs in another container) so the citation can be checked later.
            if let Some((other, path)) = value.split_once(':')
                && reg.rows.contains_key(other)
                && (path.starts_with("shelf:")
                    || (path.ends_with(".md") && !path.contains("://") && !Path::new(path).is_absolute()))
            {
                let reads = reg.rows[key]["reads"].as_array().is_some_and(|r| r.iter().any(|v| v == other));
                if other != key && !reads {
                    return Err(format!("invalid evidence: {key} does not read {other}; add {other} to {key}'s reads to cite it"));
                }
                match gate(&reg, other) {
                    Some(g) => through_gate(g, "read", read_args(path, None), Wait::Asked).map(|_| ()),
                    None => read(&reg, other, path, None).map(|_| ()),
                }
                .map_err(|e| format!("invalid evidence in {other}: {e}"))?;
                continue;
            }
            if value.starts_with("shelf:")
                || (value.ends_with(".md")
                    && !value.contains("://")
                    && !Path::new(value).is_absolute())
            {
                read(&reg, key, value, None).map_err(|e| format!("invalid local evidence: {e}"))?;
            }
        }
    }
    Ok(())
}

pub fn run(cmd: &str, args: &[String]) -> Result<Option<i32>> {
    if !matches!(cmd, "method" | "index" | "search" | "read") {
        return Ok(None);
    }
    let mut config = "library.json";
    let mut key = None;
    let mut one = None;
    let mut top = 5;
    let mut each = None;
    let mut lang = "en";
    let mut question = "";
    let mut pages = None;
    let joined: String;
    let mut pos = Vec::new();
    let mut literal = false;
    let mut web = false;
    // LIBRARY_TEXT=1 makes text the output of search and read; --json asks for JSON again.
    let mut as_text = std::env::var("LIBRARY_TEXT").is_ok_and(|v| v == "1");
    let mut session = crate::work::session();
    let mut all = false;
    let mut view = crate::view::View::default();
    let (mut work, mut given, mut as_json) = (None, false, false);
    let mut carried: Option<crate::embed::Given> = None;
    let mut args = args.iter();
    while let Some(s) = args.next() {
        if literal {
            pos.push(s.as_str());
            continue;
        }
        if s == "--" {
            literal = true;
            continue;
        }
        if s == "--help" || s == "-h" {
            return Ok(None);
        }
        let (opt, val) = s
            .split_once('=')
            .map_or((s.as_str(), None), |(k, v)| (k, Some(v)));
        if !s.starts_with('-') {
            pos.push(s.as_str());
            continue;
        }
        let mut value = || {
            val.or_else(|| args.next().map(String::as_str))
                .ok_or_else(|| format!("{opt} requires a value"))
        };
        match (cmd, opt) {
            ("search", "--web") if val.is_none() => web = true,
            ("search" | "read", "--text") if val.is_none() => as_text = true,
            ("search" | "read", "--json") if val.is_none() => as_json = true,
            ("search" | "read", "--session") => session = Some(value()?.to_owned()),
            ("read", "--work") => work = Some(value()?),
            ("read", "--stdin") if val.is_none() => given = true,
            ("read", "--lines") => view.lines = Some(crate::view::span(value()?)?),
            ("read", "--q") => view.words = Some(value()?),
            ("read", "--toc") if val.is_none() => view.toc = true,
            ("search", "--all") if val.is_none() => all = true,
            ("search", "--vector") => carried = Some(crate::embed::carried(value()?)?),
            ("method", "--lang") => lang = value()?,
            ("index" | "search" | "read", "--config") => config = value()?,
            ("index" | "search" | "read", "--library") => key = Some(value()?),
            ("index", "--original") => one = Some(value()?),
            ("search" | "read", "--question") => question = value()?,
            ("read", "--pages") => pages = Some(value()?),
            ("search", "--top") => {
                top = value()?
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n >= 1)
                    .ok_or("top must be at least 1")?
            }
            ("search", "--near") => {
                each = Some(value()?.parse::<usize>().ok().filter(|n| *n >= 1).ok_or("near must be at least 1")?)
            }
            _ => return Err(format!("unrecognized option: {opt}")),
        }
    }
    if cmd == "method" {
        if !pos.is_empty() {
            return Err("method takes no positional arguments".into());
        }
        print!(
            "{}",
            match lang {
                "en" => include_str!("../../docs/method.md"),
                "ko" => include_str!("../../docs/method.ko.md"),
                _ => return Err("lang must be en or ko".into()),
            }
        );
        return Ok(Some(0));
    }
    // A question may come as separate words (`benedict search refund window`): they are one question.
    if cmd == "search" && pos.len() > 1 {
        joined = pos.join(" ");
        pos = vec![joined.as_str()];
    }
    if pos.len() != usize::from(cmd != "index") {
        return Err(format!("wrong number of arguments for {cmd}"));
    }
    let reg = Registry::open(Path::new(config))?;
    if !reg.simple()? {
        return Ok(None);
    }
    let name = reg.key(key)?;
    // A being a gate's verifier proved gets the hits of this library and nothing beside them: not the libraries it reads,
    // the notes of its reading room, saved answers or what the operator shows beside a search.
    let hits_only = std::env::var_os(crate::gate::HITS_ONLY).is_some();
    let side = if cmd == "search" && !hits_only { side_step(name, pos[0])? } else { None };
    // A central search asks the libraries it reads while it searches itself; each answers on its own.
    let reads: Vec<&str> = if cmd == "search" && key.is_none() && !hits_only {
        reg.rows[name]["reads"]
            .as_array()
            .map(|v| v.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let wait = if reads.is_empty() { Wait::Asked } else { Wait::Beside };
    let (query, reg) = (pos.first().copied().unwrap_or(""), &reg);
    // The libraries it reads share the question: its vector is made once and handed to each.
    let shared = carried.or_else(|| (!reads.is_empty() && gate(reg, name).is_none()).then(|| question_vector(query)).flatten());
    let shared = shared.as_ref();
    // Earlier saved answers and other sessions' notes do not depend on the hits, so they are looked up beside the search.
    let beside = cmd == "search" && !hits_only && crate::records::enabled();
    let (mut output, near, notes) = std::thread::scope(|s| -> Result<(Value, Vec<Value>, _)> {
        let saved = beside.then(|| s.spawn(|| crate::records::asked(name, question, query, 3)));
        let worked = beside.then(|| s.spawn(|| crate::records::worked(name, question, query, session.as_deref(), 5)));
        let asked: Vec<_> = reads
            .iter()
            .map(|&other| (other, s.spawn(move || search_in(reg, other, query, each.unwrap_or(3), wait, false, shared))))
            .collect();
        let output = match cmd {
            "read" if given => outside(name, query)?,
            "read" => match gate(reg, name) {
                Some(g) => through_gate(g, "read", read_args(query, pages), Wait::Asked)?,
                None => read(reg, name, query, pages)?,
            },
            "index" if gate(reg, name).is_some() => {
                return Err(format!("{name} is indexed in its own container, behind its gate"));
            }
            "index" => match one {
                Some(original) => index_original(reg, name, original)?,
                None => build_index(reg, name)?,
            },
            _ => search_in(reg, name, query, top, Wait::Asked, side.is_some(), shared)?,
        };
        // The central row's `maxd` keeps only the hits of a read library within that vector distance of the
        // question; a hit whose library measured no distance cannot be judged and stays. A caller that says how many
        // hits it takes of each library (`--near`) ranks them itself and gets them all.
        let maxd = reg.rows[name]["maxd"].as_f64().filter(|_| each.is_none());
        let near = asked
            .into_iter()
            .map(|(other, handle)| {
                let mut row = json!({"library":other,"name":reg.rows[other].get("name").unwrap_or(&json!(other))});
                match handle.join().unwrap_or_else(|_| Err(format!("search of {other} failed"))) {
                    Ok(h) => {
                        let hits = h["hits"].as_array().cloned().unwrap_or_default();
                        let within = |hit: &Value| crate::passage::has_every_word(query, hit) || maxd.is_none_or(|m| hit["distance"].as_f64().is_none_or(|d| d <= m));
                        row["hits"] = Value::Array(hits.into_iter().filter(within).collect());
                        if let Some(m) = maxd {
                            row["maxd"] = json!(m);
                        }
                    }
                    Err(e) => row["error"] = json!(e),
                }
                row
            })
            .collect();
        let lost = || Err("the lookup beside the search failed".to_string());
        let notes = saved.zip(worked).map(|(a, w)| (a.join().unwrap_or_else(|_| lost()), w.join().unwrap_or_else(|_| lost())));
        Ok((output, near, notes))
    })?;
    if !reads.is_empty() {
        output["near"] = Value::Array(near);
    }
    // The question's vector is the side command's (on its standard input); the result does not carry it.
    let vector = output.as_object_mut().and_then(|o| o.remove("query_vector")).and_then(|v| {
        let v: Vec<f32> = v.as_array()?.iter().filter_map(Value::as_f64).map(|x| x as f32).collect();
        serde_json::to_string(&v).ok()
    });
    if let Some(step) = side {
        output["side"] = step.finish(vector.as_deref())?;
    }
    if cmd == "search" && !hits_only {
        sections(reg, name, question, pos[0], session.as_deref(), all, &mut output);
    }
    if let Some((saved, worked)) = notes {
        // Earlier saved answers sit beside the ranked hits and never take a place from them.
        match saved {
            Ok(rows) => output["asked"] = Value::Array(rows),
            Err(e) => output["asked_error"] = json!(e),
        }
        // What other sessions noted on their work, before the librarian files it.
        match worked {
            Ok(rows) => output["worked"] = Value::Array(rows),
            Err(e) => output["worked_error"] = json!(e),
        }
    }
    // A file given on standard input is the caller's own: it is recorded masked and printed as it was given.
    let own = given.then(|| output["text"].clone());
    if cmd != "index" {
        // Mask before the result is recorded or printed, so neither keeps the values.
        crate::redact::value(&mut output);
    }
    // What the work of a session is opened under: the user's words when the command brought them.
    let asked = if question.trim().is_empty() { query } else { question };
    let session = session.as_deref().filter(|s| !s.trim().is_empty());
    // A session's work is kept where the work commands look without --library, whichever library a page is read from.
    let home = reg.key(None).unwrap_or("main");
    if !crate::records::enabled() && work.is_some() {
        return Err("--work keeps the read on a work record in the room database; configure one with setup".into());
    }
    if crate::records::enabled() {
        match cmd {
            "read" => {
                let path = output["path"].as_str().ok_or("missing source")?.to_owned();
                let kept = crate::records::store_with(
                    name,
                    "reading",
                    question,
                    "",
                    output["text"]
                        .as_str()
                        .or_else(|| output["note"].as_str())
                        .ok_or("missing text")?,
                    &path,
                    &crate::records::Extra { session: session.unwrap_or(""), turns: "", kind: "event" },
                )?;
                output["record_id"] = kept["id"].clone();
                let did = if name == home { format!("read {path}") } else { format!("read {path} (library {name})") };
                if let Some(kept) = crate::work::pile(home, work, session, asked, &did, &path)? {
                    output["work"] = kept;
                }
            }
            "search" => {
                let mut paths = Vec::new();
                for lib in
                    std::iter::once(&output).chain(output["near"].as_array().into_iter().flatten())
                {
                    for hit in lib["hits"].as_array().into_iter().flatten() {
                        paths.push(json!({"library":lib["library"],"path":hit["path"]}));
                    }
                }
                output["record_id"] = crate::records::store_with(
                    name,
                    "search",
                    question,
                    pos[0],
                    "",
                    &serde_json::to_string(&paths).map_err(|e| e.to_string())?,
                    &crate::records::Extra { session: session.unwrap_or(""), turns: "", kind: "event" },
                )?["id"]
                    .clone();
                let record = output["record_id"].to_string();
                if let Some(kept) = crate::work::pile(home, None, session, asked, &format!("search: {}", pos[0]), &record)? {
                    output["work"] = kept;
                }
            }
            _ => {}
        }
    }
    // Semantic search that was configured but failed still prints the word results, and says so.
    let mut code = i32::from(output["semantic"]["status"] == "failed");
    if web {
        let (step, rc) = web_step(name, pos[0])?;
        output["web"] = step;
        code = rc;
    }
    if let Some(own) = own {
        output["text"] = own;
    }
    if !as_json && (as_text || view.any()) {
        crate::out::print(&text(cmd, reg, name, &output, &view));
    } else {
        crate::out::line(&output);
    }
    Ok(Some(code))
}

/// Whether text output speaks Korean: LIBRARY_LANG beginning with ko.
pub(crate) fn korean() -> bool {
    std::env::var("LIBRARY_LANG").is_ok_and(|l| l.starts_with("ko"))
}

/// The words of the text output, in English or (LIBRARY_LANG=ko) Korean.
fn label(key: &str) -> &'static str {
    match (key, korean()) {
        ("search", true) => "검색실",
        ("search", false) => "Search",
        ("other", true) => "다른 도서관",
        ("other", false) => "Other library",
        ("catalog", true) => "서지 레코드",
        ("catalog", false) => "Catalog",
        ("vectors", true) => "벡터",
        ("vectors", false) => "vectors",
        ("indexed", true) => "색인",
        ("indexed", false) => "indexed",
        ("failed", true) => "검색 못 함",
        ("failed", false) => "not searched",
        ("none", true) => "가까운 자료 없음",
        ("none", false) => "nothing near",
        ("asked", true) => "앞서 물은 질문",
        ("asked", false) => "Asked before",
        ("worked", true) => "열람실 기록 — 사서 정리 전",
        ("worked", false) => "Work notes not yet filed",
        ("today", true) => "오늘 들어온 글",
        ("today", false) => "Today's pages",
        ("tasks", true) => "회의실 과제",
        ("tasks", false) => "Meeting tasks",
        ("terms", true) => "용어",
        ("terms", false) => "Terms",
        ("tools", true) => "이미 가진 장치",
        ("tools", false) => "Tools this library already has",
        ("unused", true) => "이 검색이 쓰지 않는 설정(곁 명령 LIBRARY_SIDE_CMD로 낸다)",
        ("unused", false) => "Settings this search does not use (a side command, LIBRARY_SIDE_CMD, shows them)",
        ("lines", true) => "원문 속 줄",
        ("lines", false) => "Lines inside the hits",
        ("next", true) => "다음: 원문은 read [--library 키] 경로로 읽는다",
        ("next", false) => "Next: read the originals with read [--library KEY] PATH",
        _ => "",
    }
}

/// A hit as one line: its path, and the title from its front matter when it has one. A filed answer says it is one,
/// what it is when its front matter says so, and which answer corrected it; a document raised because a filed answer
/// names it says which answer.
pub(crate) fn hit_line(hit: &Value) -> String {
    let path = hit["path"].as_str().unwrap_or("");
    let mut tail: Vec<String> = hit["excerpt"]
        .as_str()
        .and_then(|e| e.lines().find_map(|l| l.strip_prefix("title:")))
        .map(|t| t.trim().trim_matches('"').trim().to_owned())
        .filter(|t| !t.is_empty())
        .into_iter()
        .collect();
    if hit["filed"].as_bool() == Some(true) {
        tail.push(if korean() { "[저장된 답 — 원문 아님]" } else { "[filed answer, not an original]" }.to_owned());
    }
    if let Some(status) = hit["status"].as_str() {
        tail.push(if korean() { format!("[상태: {status}]") } else { format!("[status: {status}]") });
    }
    if let Some(by) = hit["corrected_by"].as_str() {
        tail.push(if korean() { format!("[정정됨 → {by}]") } else { format!("[corrected by {by}]") });
    }
    if let Some(old) = hit["corrects"].as_str() {
        tail.push(if korean() { format!("[고친 답 — 옛 답: {old}]") } else { format!("[corrects {old}]") });
    }
    if let Some(by) = hit["cited_by"].as_str() {
        tail.push(if korean() { format!("[근거로 인용한 답: {by}]") } else { format!("[cited by {by}]") });
    }
    if let Some(d) = hit["distance"].as_f64() {
        tail.push(if korean() { format!("[거리 {d}]") } else { format!("[distance {d}]") });
    }
    if tail.is_empty() {
        path.to_owned()
    } else {
        format!("{path} — {}", tail.join(" "))
    }
}

/// `--text`: the result as lines a person or an agent reads, headed by section.
/// A file outside the library, given on standard input under its absolute path: code or a document of the caller's
/// machine that the work reads. A page of the library is never given this way, since its path would vouch for words
/// the library does not hold.
fn outside(key: &str, path: &str) -> Result<Value> {
    let b = path.as_bytes();
    let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    if !path.starts_with('/') && !drive {
        return Err("read --stdin takes the absolute path of a file outside the library; a page of the library is read by its own path".into());
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::stdin(), &mut bytes).map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Err(format!(
            "read --stdin got nothing on standard input for {path}: pipe the file in (read --stdin {path} < {path})"
        ));
    }
    let text = normalize_newlines(&String::from_utf8_lossy(&bytes));
    Ok(json!({"library":key, "path":path, "outside":true, "sha256":format!("{:x}", Sha256::digest(&bytes)), "text":text}))
}

fn text(cmd: &str, reg: &Registry, name: &str, out: &Value, view: &crate::view::View) -> String {
    let mut s = String::new();
    let end = |s: &mut String| {
        if !s.is_empty() && !s.ends_with('\n') {
            s.push('\n');
        }
    };
    if cmd == "read" {
        let lib = out["library"].as_str().unwrap_or(name);
        let body = out["text"].as_str().or_else(|| out["note"].as_str()).unwrap_or("");
        s += &format!("## {} ({lib}) sha256 {}", out["path"].as_str().unwrap_or(""), out["sha256"].as_str().unwrap_or(""));
        if view.any() {
            let count = body.lines().count();
            s += &if korean() { format!(" — {count}줄") } else { format!(" — {count} lines") };
        }
        if let Some(id) = out["work"]["id"].as_i64() {
            s += &if korean() { format!(" → 열람실 {id}") } else { format!(" → work {id}") };
        }
        s.push('\n');
        s += &if view.any() { view.show(body, korean()) } else { body.to_owned() };
        end(&mut s);
        return s;
    }
    let lib = reg.rows.get(name).and_then(|r| r.get("name")).and_then(Value::as_str).unwrap_or(name);
    s += &format!("## {} — {lib}\n", label("search"));
    let sem = &out["semantic"];
    let documents = sem["documents"].as_u64().map_or("?".to_owned(), |n| n.to_string());
    let indexed: String = out["indexed_at"].as_str().unwrap_or("").chars().take(16).collect();
    s += &format!(
        "# {} · {} {documents} {} · {} {indexed}\n",
        out["engine"].as_str().unwrap_or(""),
        label("vectors"),
        sem["status"].as_str().unwrap_or(""),
        label("indexed")
    );
    if let Some(unused) = out["unused"].as_array() {
        let names: Vec<&str> = unused.iter().filter_map(Value::as_str).collect();
        s += &format!("# {}: {}\n", label("unused"), names.join(", "));
    }
    for (i, c) in out["catalog"].as_array().into_iter().flatten().enumerate() {
        let summary = c["summary"].as_str().or_else(|| c["title"].as_str()).unwrap_or("");
        s += &format!("# {} {}. {} — {summary}\n", label("catalog"), i + 1, c["path"].as_str().unwrap_or(""));
    }
    for h in out["hits"].as_array().into_iter().flatten() {
        s += &hit_line(h);
        s.push('\n');
    }
    if let Some(rows) = out["lines"].as_array().filter(|r| !r.is_empty()) {
        s += &format!("## {}
", label("lines"));
        for r in rows {
            s += &format!("{}:{} {}
", r["path"].as_str().unwrap_or(""), r["line"], r["text"].as_str().unwrap_or(""));
        }
    }
    for a in out["asked"].as_array().into_iter().flatten() {
        if let Some(q) = a["question"].as_str().filter(|q| !q.is_empty()) {
            // The answer kept only as a record is read here, so its first line and source come with it.
            let first: String = a["answer"].as_str().unwrap_or("").lines().next().unwrap_or("").chars().take(160).collect();
            let source = a["source"].as_str().unwrap_or("").lines().next().unwrap_or("");
            let source = if source.is_empty() { String::new() } else { format!(" [{source}]") };
            s += &format!("# {} — #{} {q} → {first}{source}\n", label("asked"), a["id"]);
        }
    }
    if let Some(rows) = out["worked"].as_array().filter(|r| !r.is_empty()) {
        s += &format!("## {}\n", label("worked"));
        for r in rows {
            let topic: String = r["question"].as_str().unwrap_or("").chars().take(40).collect();
            let first: String = r["answer"].as_str().unwrap_or("").lines().next().unwrap_or("").chars().take(160).collect();
            s += &format!("#{} [work {} {topic}] {first}\n", r["id"], r["work"]);
        }
    }
    for part in ["tools", "today", "tasks", "terms"] {
        if let Some(rows) = out[part].as_array().filter(|r| !r.is_empty()) {
            s += &format!("## {}\n", label(part));
            for r in rows {
                match r.as_str() {
                    Some(line) => s += line,
                    None => s += &format!("#{} {}", r["id"], r["question"].as_str().unwrap_or("")),
                }
                s.push('\n');
            }
        }
    }
    if let Some(side) = out["side"]["output"].as_str() {
        s += side;
        end(&mut s);
    }
    if let Some(n) = out["seen"].as_u64() {
        s += &if korean() {
            format!("# 이 세션에 이미 보인 곁 줄 {n}개는 뺐다 (모두 보기: --all)\n")
        } else {
            format!("# {n} side lines this session was already shown are left out (--all shows them)\n")
        };
    }
    // Libraries with nothing near share one line, so the ones that found something are not pushed down.
    let mut nothing: Vec<String> = Vec::new();
    let mut nothing_limit = String::new();
    for n in out["near"].as_array().into_iter().flatten() {
        // The name for a person, and the key a later --library needs.
        let other = match (n["name"].as_str(), n["library"].as_str()) {
            (Some(name), Some(key)) => format!("{name} [{key}]"),
            (Some(one), None) | (None, Some(one)) => one.to_string(),
            (None, None) => String::new(),
        };
        let hits = n["hits"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        if let Some(e) = n["error"].as_str() {
            s += &format!("## {} — {other}: {} ({e})\n", label("other"), label("failed"));
        } else if hits.is_empty() {
            nothing_limit = match (n["maxd"].as_f64(), korean()) {
                (Some(m), true) => format!(" (거리 {m} 안)"),
                (Some(m), false) => format!(" (within distance {m})"),
                (None, _) => String::new(),
            };
            nothing.push(other);
        } else {
            let top = if korean() { format!("그 도서관 순위 {}건", hits.len()) } else { format!("its top {}", hits.len()) };
            s += &format!("## {} — {other} ({top})\n", label("other"));
            for h in hits {
                s += &hit_line(h);
                s.push('\n');
            }
        }
    }
    if !nothing.is_empty() {
        s += &format!("## {} — {}{nothing_limit}: {}\n", label("other"), label("none"), nothing.join(", "));
    }
    if let Some(web) = out["web"]["output"].as_str() {
        s += web;
        end(&mut s);
        if let Some(took) = out["web"]["seconds"].as_f64() {
            s += &if korean() { format!("# 웹 보충 {took}초\n") } else { format!("# web step: {took} s\n") };
        }
    }
    s += &format!("## {}\n", label("next"));
    if let Some(w) = out["web"].as_str() {
        s += &if korean() {
            format!("# 안의 근거가 약함 — 공개 자료로 보충(검색어가 밖으로 나가고 몇 분 걸림, 안내만): {w}\n")
        } else {
            format!("# The inside evidence looks thin — fill it from a public source (the terms leave the library and take minutes; a hint only): {w}\n")
        };
    }
    if let Some(id) = out["work"]["id"].as_i64() {
        s += &if korean() {
            format!("## 열람실 — {id} (이 세션의 열람실: 이 세션이 찾고 읽는 것이 여기에 쌓인다 · 판단은 benedict work note {id} \"판단\" \"출처\")\n")
        } else {
            format!("## Work — {id} (this session's work: what the session searches and reads piles here; note a judgment with benedict work note {id} \"JUDGMENT\" \"SOURCE\")\n")
        };
    }
    s
}

/// What a search shows beside its hits from the registry (sections.rs): today's pages, the meeting tasks and the
/// terms in the question, each under its own key when it has lines, and a failing one under `<key>_error`. A session
/// is not shown a side line twice; `seen` counts the lines left out.
fn sections(
    reg: &Registry,
    name: &str,
    question: &str,
    query: &str,
    session: Option<&str>,
    all: bool,
    output: &mut Value,
) {
    use crate::sections as side;
    let row = &reg.rows[name];
    let unused = side::unused(row);
    if !unused.is_empty() {
        output["unused"] = json!(unused);
    }
    let text = format!("{question} {query}");
    let mut seen = side::Seen::open(reg, session, all);
    let mut put = |key: &str, found: Result<Option<Vec<Value>>>, seen: &mut side::Seen| match found {
        Ok(Some(rows)) => {
            let rows: Vec<Value> = rows
                .into_iter()
                .filter(|r| seen.keep(key, &r.as_str().map_or_else(|| r["id"].to_string(), str::to_owned)))
                .collect();
            if !rows.is_empty() {
                output[key] = Value::Array(rows);
            }
        }
        Ok(None) => {}
        Err(e) => output[format!("{key}_error")] = json!(e),
    };
    let strings = |r: Result<Option<Vec<String>>>| r.map(|o| o.map(|l| l.into_iter().map(Value::String).collect()));
    put("today", strings(side::today(reg, name, &text)), &mut seen);
    put("tasks", side::tasks(name, row, question, query), &mut seen);
    put("terms", strings(side::terms(reg, name, &text)), &mut seen);
    put("tools", strings(side::tools(reg, name, &text)), &mut seen);
    let asked = if question.trim().is_empty() { query } else { question };
    if let Some(hint) = side::web_hint(name, asked, &output["hits"]) {
        output["web"] = json!(hint);
    }
    if let Some(out) = output["side"]["output"].as_str().map(str::to_owned) {
        output["side"]["output"] = json!(seen.side(&out));
    }
    if seen.left_out > 0 {
        output["seen"] = json!(seen.left_out);
    }
    seen.save();
}

/// The web step after the inside results. LIBRARY_WEB_CMD is a command line (`crate::command_line`); it receives the library key and
/// the search terms as two more arguments and nothing else. Without it nothing leaves the library and the step says
/// how an agent keeps a public source it found itself.
fn web_step(key: &str, query: &str) -> Result<(Value, i32)> {
    let Some(cmd) = std::env::var("LIBRARY_WEB_CMD")
        .ok()
        .filter(|s| !s.trim().is_empty())
    else {
        let next = format!(
            "LIBRARY_WEB_CMD is not set, so nothing left the library. Find public sources with your own web search \
             tool, then keep each one with: benedict web-source --library {key} PUBLIC_QUERY SOURCE_URL"
        );
        return Ok((json!({"library":key,"configured":false,"next":next}), 1));
    };
    let mut step = Step::start("web", &cmd, key, query, crate::waits::set("LIBRARY_WEB_TIMEOUT")?, false)?.finish(None)?;
    let code = step["exit_code"].as_i64().unwrap_or(1) as i32;
    step["library"] = json!(key);
    step["configured"] = json!(true);
    Ok((step, code))
}

/// The side step of a search: what a deployment shows beside the hits, such as today's pages or its decision
/// records. LIBRARY_SIDE_CMD is a command line that receives the library key and the search terms like the web
/// step. It starts before the search and is collected after it, so it adds no time unless it is the slower of the two.
/// It is stopped long past what it took before (`waits`); LIBRARY_SIDE_TIMEOUT (whole seconds) sets the limit. Its
/// standard input brings the question's vector, one JSON array on one line, once the search made it, so it need not embed
/// the question again; it closes empty when the search made none (no embedding server, or a library without vectors).
fn side_step(key: &str, query: &str) -> Result<Option<Step>> {
    let Some(cmd) = std::env::var("LIBRARY_SIDE_CMD")
        .ok()
        .filter(|s| !s.trim().is_empty())
    else {
        return Ok(None);
    };
    let limit = crate::waits::set("LIBRARY_SIDE_TIMEOUT")?.or_else(|| crate::waits::plan(SIDE));
    Step::start("side", &cmd, key, query, limit, true).map(Some)
}

/// The name the side step's times are kept under.
const SIDE: &str = "side step";

/// A deployment's command line (`crate::command_line`: `sh` on Unix, the program itself on Windows) with the library
/// key and the search terms (the intake folder, for the librarian's intake) as its last two arguments
/// and nothing else. It is stopped when its limit passes, and when the search ends without collecting it.
pub(crate) struct Step {
    what: &'static str,
    child: std::process::Child,
    input: Option<std::process::ChildStdin>,
    out: fs::File,
    err: fs::File,
    limit: Option<std::time::Duration>,
    began: Instant,
}

impl Step {
    pub(crate) fn start(what: &'static str, cmd: &str, key: &str, query: &str, limit: Option<std::time::Duration>, piped: bool) -> Result<Step> {
        use std::process::Stdio;
        let io = |e: std::io::Error| format!("{what} step: {e}");
        let out = tempfile::tempfile().map_err(io)?;
        let err = tempfile::tempfile().map_err(io)?;
        let (mut command, program) = crate::command_line(cmd).map_err(|e| format!("{what} step: {e}"))?;
        let mut child = command
            .arg(key)
            .arg(query)
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(out.try_clone().map_err(io)?)
            .stderr(err.try_clone().map_err(io)?)
            .spawn()
            .map_err(|e| crate::start_error(&program, &format!("{what} step"), e))?;
        let input = child.stdin.take();
        Ok(Step { what, child, input, out, err, limit, began: Instant::now() })
    }

    /// Its exit code (124 when it was stopped at the limit), what it printed, and why it failed. `input` is written
    /// to its standard input first, which then closes.
    pub(crate) fn finish(mut self, input: Option<&str>) -> Result<Value> {
        use std::io::{Read, Seek, Write};
        if let Some(mut pipe) = self.input.take()
            && let Some(line) = input
        {
            // A command that does not read it may have ended; that is not a failure.
            let _ = writeln!(pipe, "{line}");
        }
        let what = self.what;
        let io = |e: std::io::Error| format!("{what} step: {e}");
        let status = loop {
            if let Some(status) = self.child.try_wait().map_err(io)? {
                break Some(status);
            }
            if self.limit.is_some_and(|l| self.began.elapsed() >= l) {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let text = |file: &mut fs::File| -> Result<String> {
            let mut bytes = Vec::new();
            file.rewind().map_err(io)?;
            file.read_to_end(&mut bytes).map_err(io)?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        };
        let (stdout, stderr) = (text(&mut self.out)?, text(&mut self.err)?);
        let code = status.map_or(124, |s| s.code().unwrap_or(1));
        // How long the step took, to a tenth of a second.
        let took = self.began.elapsed();
        if what == "side" {
            crate::waits::keep(SIDE, took, status.is_none());
        }
        let took = took.as_secs_f64();
        let mut step = json!({"exit_code":code,"output":stdout,"seconds":(took * 10.0).round() / 10.0});
        if status.is_none() {
            step["error"] = json!(format!("{what} step stopped after {} seconds", self.limit.unwrap_or_default().as_secs_f64().ceil()));
        } else if !stderr.trim().is_empty() {
            step["error"] = json!(stderr.trim());
        }
        Ok(step)
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A full index read "old" text, then a save wrote the pages before the index was written.
    #[test]
    fn a_page_saved_while_a_full_index_reads_keeps_its_new_text() {
        let tmp = tempfile::tempdir().unwrap();
        let root = crate::files::real_path(tmp.path()).unwrap();
        for (name, text) in [("Saved.md", "# Saved\nnew"), ("Back.md", "# Back\nagain"), ("Same.md", "# Same\nas read")] {
            fs::write(root.join(name), text).unwrap();
        }
        fs::create_dir(root.join("other")).unwrap();
        fs::write(root.join("other/Out.md"), "# Out\nof the named folders").unwrap();
        let doc = |path: &str, text: &str| indexed(path.into(), text, hash_of(text));
        let mut held = vec![
            doc("Saved.md", "# Saved\nold"),
            doc("Same.md", "# Same\nas read"),
            doc("Deleted.md", "# Deleted\nsince"),
            doc("shelf:x.md", "# X"),
        ];
        let mut left: HashMap<String, String> =
            ["Back.md", "Gone.md", "other/Out.md", "shelf:y.md"].map(|p| (p.to_owned(), String::new())).into();
        // The named folders do not include other/, so its page leaves the index though the file is there.
        let dirs = ["Back.md", "Saved.md"].map(PathBuf::from);
        settle(&root, Some(&dirs), &mut held, &mut left).unwrap();
        let mut now: Vec<(String, String)> = held.into_iter().map(|d| (d.path, d.hash)).collect();
        now.sort();
        let want = |path: &str, text: &str| (path.to_owned(), hash_of(text));
        assert_eq!(
            now,
            [
                want("Back.md", "# Back\nagain"),
                want("Same.md", "# Same\nas read"),
                want("Saved.md", "# Saved\nnew"),
                want("shelf:x.md", "# X")
            ]
        );
        let mut gone: Vec<String> = left.into_keys().collect();
        gone.sort();
        assert_eq!(gone, ["Deleted.md", "Gone.md", "other/Out.md", "shelf:y.md"]);
    }
}
