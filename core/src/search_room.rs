//! The search room. It loads each library's index from the database into memory once (catalog,
//! word counts and lengths, no document text) and answers searches from it. When the librarian
//! writes a new version, the room keeps answering from the old one until the new one is loaded.
use crate::index_store::{self, Changes, IndexRow, IndexState};
use crate::local::{Registry, hangul, read, stem, words};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::BufRead;
use std::ops::Bound;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

const INVALID: &str = "invalid index; rebuild index";
const MISSING: &str = "prebuilt index missing; run index or librarian before search";
const MISMATCH: &str = "index does not match selected library; rebuild index";
/// Loading runs on its own thread. A search waits at most this long for it, so the room's other
/// requests are not held up; a small index is ready within it.
const LOAD_WAIT: Duration = Duration::from_millis(300);

/// A search that finds the index behind waits this long for the changes to be taken in. They are read by document, so
/// it is short: a whole load of 96,000 documents took one to four minutes, and a document just written was not found
/// until its end.
const CHANGES_WAIT: Duration = Duration::from_secs(2);
/// More changed documents than this are taken in by a whole load.
const CHANGES_MOST: usize = 500;

/// How often each word is in a text.
fn counted(text: &str) -> BTreeMap<String, u32> {
    let mut counter = BTreeMap::new();
    for word in words(text) {
        *counter.entry(word).or_insert(0) += 1;
    }
    counter
}

/// One library's index in memory.
pub(crate) struct Index {
    pub state: IndexState,
    paths: Vec<String>,
    titles: Vec<String>,
    summaries: Vec<String>,
    hashes: Vec<String>,
    lengths: Vec<u64>,
    postings: BTreeMap<String, Vec<(u32, u32)>>,
    title_words: Vec<Vec<String>>,
    summary_words: Vec<BTreeMap<String, u32>>,
    /// The documents with each file name, so a source a filed answer names by file name alone is found.
    names: HashMap<String, Vec<u32>>,
    korean: bool,
    /// Unit-length vectors of document parts, when the librarian has embedded them.
    vectors: Vec<(u32, Vec<f32>)>,
    /// How many documents have a vector, and whether that is every document; counted by the first search.
    covered: OnceLock<(usize, bool)>,
}

/// The dot product, eight sums side by side: added one after another, the compiler may not use wide registers, and
/// comparing the question with 183,409 vectors was most of a search's work.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (left, right) = (a.chunks_exact(8), b.chunks_exact(8));
    let rest: f32 = left.remainder().iter().zip(right.remainder()).map(|(x, y)| x * y).sum();
    let mut sums = [0f32; 8];
    for (x, y) in left.zip(right) {
        for i in 0..8 {
            sums[i] += x[i] * y[i];
        }
    }
    sums.iter().sum::<f32>() + rest
}

/// Reciprocal rank fusion constant. With a small constant the document one ranking puts first stays above documents
/// both rankings put in the middle. Measured on a 33-question answer set over 19,570 documents: answers in the top
/// three 28 with k = 60 and 30 with k = 3, mean reciprocal rank 0.833 and 0.889; k = 1 and k = 10 gave 30 and 30,
/// 0.884 and 0.864.
const RRF_K: f64 = 3.0;
/// Each ranking contributes this many candidates before fusion.
const CANDIDATES: usize = 50;
/// The first hits that also show the lines of their part nearest the question in meaning, and how many of those
/// lines each shows. Lines chosen by shared words miss an answer worded unlike the question: on a 16-question
/// answer set over a 238-document library the answering document was in the top three for 10 questions, yet for 5 of
/// them the answer's words were in that document and in none of the five word lines.
const MEANING_HITS: usize = 3;
const MEANING_LINES: usize = 6;
/// A document that a filed answer among the ranked names as a source scores at least this share of the answer's
/// score, so the original an answer was made from ranks near the answer instead of out of sight. Simulated on the
/// 33-question answer set over 21,010 documents: answers in the top three 30 without it, 30 with 0.5 and 0.6,
/// 32 with 0.7, 31 with 0.8 and 0.9, 28 with 1.0 (sources then push other hits down).
const CITED: f64 = 0.7;

/// The answer that corrects it scores at least what the corrected answer scored, so the correction shows where the
/// wrong answer was; the corrected answer's sources are raised from its lowered score.
/// A filed answer that a later answer corrected (`corrected_by` in its front matter) keeps this share of its score,
/// so it stays findable, below the answer that corrects it. Not measured on an answer set: no page carried the key
/// when this was written.
const CORRECTED: f64 = 0.5;

/// The fused score of every document in either ranking, in no particular order.
fn fuse(by_words: &[u32], by_meaning: &[u32]) -> Vec<(f64, u32)> {
    let mut fused: HashMap<u32, f64> = HashMap::new();
    for ranking in [by_words, by_meaning] {
        for (rank, doc) in ranking.iter().enumerate() {
            *fused.entry(*doc).or_default() += 1.0 / (RRF_K + rank as f64 + 1.0);
        }
    }
    fused.into_iter().map(|(doc, s)| (s, doc)).collect()
}

/// One query word: its stem, and the documents that hold it with the summed count.
struct Found<'a> {
    word: &'a str,
    stem: Option<&'a str>,
    docs: HashMap<u32, u64>,
}

#[derive(Default)]
struct Builder {
    catalog: Vec<(String, String, String, String)>,
    ids: HashMap<String, u32>,
    sorted: bool,
    lengths: Vec<Option<u64>>,
    postings: BTreeMap<String, Vec<(u32, u32)>>,
    vectors: Vec<(u32, Vec<f32>)>,
}

impl Builder {
    fn sort(&mut self) {
        if !self.sorted {
            self.catalog.sort_by(|a, b| a.0.cmp(&b.0));
            self.ids = (0..)
                .zip(&self.catalog)
                .map(|(id, row)| (row.0.clone(), id))
                .collect();
            self.lengths = vec![None; self.catalog.len()];
            self.sorted = true;
        }
    }

    fn id(&mut self, path: &str) -> Result<u32> {
        self.sort();
        self.ids.get(path).copied().ok_or_else(|| INVALID.into())
    }

    fn row(&mut self, row: IndexRow) -> Result<()> {
        match row {
            IndexRow::Catalog { path, title, summary, hash } => {
                if self.sorted {
                    return Err(INVALID.into());
                }
                self.catalog.push((path, title, summary, hash));
            }
            IndexRow::Length { path, length } => {
                let id = self.id(&path)?;
                self.lengths[id as usize] = Some(length);
            }
            IndexRow::Term { path, word, freq } => {
                let id = self.id(&path)?;
                let freq = u32::try_from(freq).map_err(|_| INVALID)?;
                match self.postings.get_mut(word.as_str()) {
                    Some(docs) => docs.push((id, freq)),
                    None => {
                        self.postings.insert(word, vec![(id, freq)]);
                    }
                }
            }
            IndexRow::Vector { path, vec } => {
                // Vectors of a document the index no longer holds wait for the librarian's next cycle.
                if let Some(&id) = self.ids.get(&path) {
                    self.vectors.push((id, vec));
                }
            }
        }
        Ok(())
    }

    fn finish(mut self, state: IndexState) -> Result<Index> {
        self.sort();
        if state.documents != self.catalog.len() as u64 {
            return Err(INVALID.into());
        }
        let lengths = self
            .lengths
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or(INVALID)?;
        let mut paths = Vec::new();
        let mut titles = Vec::new();
        let mut summaries = Vec::new();
        let mut hashes = Vec::new();
        for (path, title, summary, hash) in self.catalog {
            paths.push(path);
            titles.push(title);
            summaries.push(summary);
            hashes.push(hash);
        }
        let mut index = Index::from_parts(state, paths, [titles, summaries, hashes], lengths, self.postings);
        index.vectors = self.vectors;
        Ok(index)
    }
}

impl Index {
    fn from_parts(
        state: IndexState,
        paths: Vec<String>,
        [titles, summaries, hashes]: [Vec<String>; 3],
        lengths: Vec<u64>,
        postings: BTreeMap<String, Vec<(u32, u32)>>,
    ) -> Index {
        let title_words = titles.iter().map(|t| words(t).collect()).collect();
        let summary_words = summaries
            .iter()
            .map(|s| counted(s))
            .collect();
        let korean = postings.keys().any(|w| w.chars().any(hangul));
        let mut names: HashMap<String, Vec<u32>> = HashMap::new();
        for (doc, path) in (0..).zip(&paths) {
            names.entry(file_name(path).to_owned()).or_default().push(doc);
        }
        Index {
            state,
            paths,
            titles,
            summaries,
            hashes,
            lengths,
            postings,
            title_words,
            summary_words,
            names,
            korean,
            vectors: Vec::new(),
            covered: OnceLock::new(),
        }
    }

    /// The library's current index from the database; None before its first index.
    pub(crate) fn load(key: &str) -> Result<Option<Index>> {
        let mut builder = Builder::default();
        let state = index_store::load(key, &mut |row| builder.row(row))?;
        state.map(|state| builder.finish(state)).transpose()
    }

    /// How many documents the index holds; the empty number of one that is gone is none.
    fn live(&self) -> usize {
        self.paths.iter().filter(|p| !p.is_empty()).count()
    }

    /// The document at a path.
    fn at(&self, path: &str) -> Option<u32> {
        self.names.get(file_name(path))?.iter().copied().find(|&doc| self.paths[doc as usize] == path)
    }

    /// What changed in the database since this index was loaded; None when it is loaded whole instead.
    fn changes(&self, key: &str) -> Result<Option<Changes>> {
        let had = self.paths.iter().zip(&self.hashes).filter(|(p, _)| !p.is_empty());
        index_store::changes(key, &had.map(|(p, h)| (p.as_str(), h.as_str())).collect(), CHANGES_MOST)
    }

    /// Take the changes in. A document written again keeps its number; the number of one that is gone stays empty, so
    /// no ranking finds it, until the next whole load. The vectors of the others stay those of the version loaded.
    fn take(&mut self, changes: Changes) -> Result<()> {
        let mut rows: Vec<(u32, IndexRow)> = Vec::with_capacity(changes.rows.len());
        let mut old: HashSet<u32> = changes.gone.iter().filter_map(|path| self.at(path)).collect();
        for path in &changes.gone {
            if let Some(doc) = self.at(path) {
                if let Some(same) = self.names.get_mut(file_name(path)) {
                    same.retain(|&d| d != doc);
                }
                let doc = doc as usize;
                for column in [&mut self.paths, &mut self.titles, &mut self.summaries, &mut self.hashes] {
                    column[doc].clear();
                }
                self.lengths[doc] = 0;
                self.title_words[doc].clear();
                self.summary_words[doc].clear();
            }
        }
        for row in changes.rows {
            let path = match &row {
                IndexRow::Catalog { path, .. }
                | IndexRow::Length { path, .. }
                | IndexRow::Term { path, .. }
                | IndexRow::Vector { path, .. } => path,
            };
            let doc = match self.at(path) {
                Some(doc) => {
                    if matches!(row, IndexRow::Catalog { .. }) && !self.hashes[doc as usize].is_empty() {
                        old.insert(doc);
                    }
                    doc
                }
                None => {
                    let doc = u32::try_from(self.paths.len()).map_err(|_| INVALID)?;
                    self.names.entry(file_name(path).to_owned()).or_default().push(doc);
                    self.paths.push(path.clone());
                    for column in [&mut self.titles, &mut self.summaries, &mut self.hashes] {
                        column.push(String::new());
                    }
                    self.lengths.push(0);
                    self.title_words.push(Vec::new());
                    self.summary_words.push(BTreeMap::new());
                    doc
                }
            };
            rows.push((doc, row));
        }
        if !old.is_empty() {
            self.postings.retain(|_, docs| {
                docs.retain(|(doc, _)| !old.contains(doc));
                !docs.is_empty()
            });
            self.vectors.retain(|(doc, _)| !old.contains(doc));
        }
        for (doc, row) in rows {
            let at = doc as usize;
            match row {
                IndexRow::Catalog { title, summary, hash, .. } => {
                    self.title_words[at] = words(&title).collect();
                    self.summary_words[at] = counted(&summary);
                    (self.titles[at], self.summaries[at], self.hashes[at]) = (title, summary, hash);
                }
                IndexRow::Length { length, .. } => self.lengths[at] = length,
                IndexRow::Term { word, freq, .. } => {
                    self.korean |= word.chars().any(hangul);
                    self.postings.entry(word).or_default().push((doc, u32::try_from(freq).map_err(|_| INVALID)?));
                }
                IndexRow::Vector { vec, .. } => self.vectors.push((doc, vec)),
            }
        }
        self.covered = OnceLock::new();
        let vectors_at = std::mem::take(&mut self.state.vectors_at);
        self.state = IndexState { vectors_at, ..changes.state };
        Ok(())
    }

    fn first_from(&self, part: &str) -> Option<&str> {
        self.postings
            .range::<str, _>((Bound::Included(part), Bound::Unbounded))
            .next()
            .map(|(word, _)| word.as_str())
    }

    /// For each query word, every document that holds it, or a word that begins with its stem.
    fn found<'a>(&'a self, words: &'a BTreeSet<String>) -> Vec<Found<'a>> {
        words
            .iter()
            .map(|word| {
                let stem = stem(word, &|part| self.first_from(part));
                let mut docs = HashMap::new();
                match stem {
                    Some(stem) => {
                        for (_, postings) in self
                            .postings
                            .range::<str, _>((Bound::Included(stem), Bound::Unbounded))
                            .take_while(|(w, _)| w.starts_with(stem))
                        {
                            for &(doc, freq) in postings {
                                *docs.entry(doc).or_insert(0) += u64::from(freq);
                            }
                        }
                    }
                    None => {
                        for &(doc, freq) in self.postings.get(word.as_str()).into_iter().flatten() {
                            docs.insert(doc, u64::from(freq));
                        }
                    }
                }
                Found { word, stem, docs }
            })
            .collect()
    }

    /// BM25 over the documents, highest score first, then by path.
    fn rank(&self, found: &[Found<'_>], top: usize) -> Vec<(f64, u32)> {
        let n = self.live() as f64;
        let total: f64 = self.lengths.iter().map(|&l| l as f64).sum();
        let average = if total == 0.0 { 1.0 } else { total / n };
        let candidates: BTreeSet<u32> = found.iter().flat_map(|f| f.docs.keys().copied()).collect();
        let mut ranked: Vec<(f64, u32)> = candidates
            .into_iter()
            .map(|doc| {
                let len = self.lengths[doc as usize] as f64;
                let mut score = 0.0;
                for f in found {
                    if let Some(&freq) = f.docs.get(&doc).filter(|&&c| c > 0) {
                        let df = f.docs.len() as f64;
                        let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
                        let freq = freq as f64;
                        score += idf * freq * 2.5 / (freq + 1.5 * (0.25 + 0.75 * len / average));
                    }
                }
                (score, doc)
            })
            .collect();
        ranked.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then(self.paths[a.1 as usize].cmp(&self.paths[b.1 as usize]))
        });
        ranked.truncate(top);
        ranked
    }

    /// Up to three catalog rows: most query words in the title first, then BM25 over the summaries, then path.
    /// With `cards`, only documents whose path starts with one of them, and when the library has vectors that word
    /// order is fused with their order by meaning (`nearest`), as the hits are.
    fn catalog(&self, found: &[Found<'_>], cards: &[&str], nearest: &[u32]) -> Vec<usize> {
        let under = |doc: usize| cards.is_empty() || cards.iter().any(|p| self.paths[doc].starts_with(p));
        let matches =
            |f: &Found<'_>, word: &str| word == f.word || f.stem.is_some_and(|s| word.starts_with(s));
        let counts: Vec<Vec<u64>> = found
            .iter()
            .map(|f| {
                self.summary_words
                    .iter()
                    .map(|counter| {
                        counter
                            .iter()
                            .filter(|(word, _)| matches(f, word))
                            .map(|(_, &c)| u64::from(c))
                            .sum()
                    })
                    .collect()
            })
            .collect();
        let df: Vec<f64> = counts
            .iter()
            .map(|column| column.iter().filter(|&&c| c > 0).count() as f64)
            .collect();
        let n = self.live() as f64;
        let lengths: Vec<f64> = self
            .summary_words
            .iter()
            .map(|c| c.values().map(|&v| f64::from(v)).sum())
            .collect();
        let total: f64 = lengths.iter().sum();
        let average = if total == 0.0 { 1.0 } else { total / n };
        let mut rows = Vec::new();
        for doc in 0..self.paths.len() {
            if !under(doc) {
                continue;
            }
            let titled = found
                .iter()
                .filter(|f| self.title_words[doc].iter().any(|w| matches(f, w)))
                .count();
            let mut score = 0.0;
            for (column, &df) in counts.iter().zip(&df) {
                let freq = column[doc] as f64;
                if freq > 0.0 {
                    let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
                    score += idf * freq * 2.5 / (freq + 1.5 * (0.25 + 0.75 * lengths[doc] / average));
                }
            }
            if titled > 0 || score > 0.0 {
                rows.push((titled, score, doc));
            }
        }
        rows.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(b.1.total_cmp(&a.1))
                .then(self.paths[a.2].cmp(&self.paths[b.2]))
        });
        if cards.is_empty() || nearest.is_empty() {
            return rows.into_iter().take(3).map(|r| r.2).collect();
        }
        let by_words: Vec<u32> = rows.iter().take(CANDIDATES).map(|r| r.2 as u32).collect();
        let by_meaning: Vec<u32> =
            nearest.iter().copied().filter(|&doc| under(doc as usize)).take(CANDIDATES).collect();
        let mut fused = fuse(&by_words, &by_meaning);
        fused.sort_by(|a, b| b.0.total_cmp(&a.0).then(self.paths[a.1 as usize].cmp(&self.paths[b.1 as usize])));
        fused.into_iter().take(3).map(|r| r.1 as usize).collect()
    }

    /// A document's text now, and whether it is a shelf original that changed since the index or cannot be read.
    /// A wiki page shows its current text.
    /// `kept` holds the texts the librarian keeps of shelf originals (None: it keeps none, so the original is read).
    fn original(
        &self,
        reg: &Registry,
        key: &str,
        shelf: Option<&crate::shelf::Shelf>,
        doc: usize,
        kept: &mut HashMap<String, Option<String>>,
    ) -> (String, bool) {
        let path = &self.paths[doc];
        if let (Some(root), Some(name)) = (shelf, path.strip_prefix("shelf:")) {
            self.keep_texts(key, [doc], kept);
            let (original, part) = crate::passage::parse(name).map_or((name, None), |(o, first, last)| (o, Some((first, last))));
            let read = || crate::shelf::read(root, original).map(|(text, _)| text).unwrap_or_default();
            let full = kept.get(original).cloned().flatten().unwrap_or_else(read);
            let text = match part {
                Some((first, last)) if !full.is_empty() => crate::passage::text(original, &full, first, last),
                _ => full,
            };
            let changed = format!("{:x}", Sha256::digest(text.as_bytes())) != self.hashes[doc];
            return (text, changed);
        }
        let text = read(reg, key, path, None)
            .ok()
            .and_then(|v| v["text"].as_str().map(str::to_owned))
            .unwrap_or_default();
        (text, false)
    }

    /// Reads into `kept`, in one query, the kept texts of the shelf originals among `docs` that it does not hold yet.
    fn keep_texts(&self, key: &str, docs: impl IntoIterator<Item = usize>, kept: &mut HashMap<String, Option<String>>) {
        let names: BTreeSet<String> = docs
            .into_iter()
            .filter_map(|doc| self.paths[doc].strip_prefix("shelf:"))
            .map(|name| crate::passage::parse(name).map_or(name, |(original, _, _)| original))
            .filter(|name| !kept.contains_key(*name))
            .map(str::to_owned)
            .collect();
        let names: Vec<String> = names.into_iter().collect();
        let mut found = crate::shelf_text::stored_many(key, &names);
        for name in names {
            let text = found.remove(&name);
            kept.insert(name, text);
        }
    }

    /// The document a filed answer's source names: its path, its shelf path, or its file name. When several
    /// documents share the file name, the one the question's words score highest (`words`), then by path; none when
    /// the words score none of them. Naming none of them dropped the source: in a large library 1,607 of 31,440
    /// sources in filed answers were names several documents share, most of them a law kept in two folders, so the
    /// law an answer was made from did not come up beside the answer.
    fn named(&self, source: &str, words: &dyn Fn(u32) -> f64) -> Option<u32> {
        for path in [source.to_owned(), format!("shelf:{source}")] {
            if let Ok(at) = self.paths.binary_search(&path) {
                return Some(at as u32);
            }
        }
        let docs = self.names.get(file_name(source))?;
        if let [doc] = docs.as_slice() {
            return Some(*doc);
        }
        docs.iter()
            .map(|&doc| (words(doc), doc))
            .filter(|&(score, _)| score > 0.0)
            .min_by(|a, b| b.0.total_cmp(&a.0).then(self.paths[a.1 as usize].cmp(&self.paths[b.1 as usize])))
            .map(|(_, doc)| doc)
    }

    /// The ranking with the sources of its filed answers: each document a filed answer names (`cited`) scores at
    /// least CITED times the answer's score. Also, for each document whose score that raised, the answer citing it.
    /// `cited` gives a filed answer's sources and the later answer that corrected it, when one did: a corrected
    /// answer keeps CORRECTED times its score, and the answer that corrects it scores at least what it scored.
    /// `found` are the question's words, which choose among documents that share a named file name.
    fn cite(
        &self,
        ranked: Vec<(f64, u32)>,
        found: &[Found<'_>],
        cited: &mut dyn FnMut(u32) -> (Vec<String>, Option<String>),
    ) -> (Vec<(f64, u32)>, HashMap<u32, u32>) {
        let scores: std::cell::OnceCell<HashMap<u32, f64>> = std::cell::OnceCell::new();
        let words = |doc: u32| {
            let scores = scores.get_or_init(|| self.rank(found, usize::MAX).into_iter().map(|(s, d)| (d, s)).collect());
            scores.get(&doc).copied().unwrap_or(0.0)
        };
        let mut best: HashMap<u32, f64> = ranked.iter().map(|&(score, doc)| (doc, score)).collect();
        let mut by = HashMap::new();
        let mut lowered = Vec::new();
        for &(score, answer) in &ranked {
            if !self.paths[answer as usize].starts_with("queries/") {
                continue;
            }
            let (sources, correction) = cited(answer);
            let mut score = score;
            if let Some(correction) = correction {
                lowered.push(answer);
                if let Some(doc) = self.named(&correction, &words).filter(|&doc| doc != answer) {
                    let now = best.entry(doc).or_insert(0.0);
                    if score > *now {
                        *now = score;
                    }
                }
                score *= CORRECTED;
            }
            for source in sources {
                let Some(doc) = self.named(&source, &words).filter(|&doc| doc != answer) else {
                    continue;
                };
                let now = best.entry(doc).or_insert(0.0);
                if score * CITED > *now {
                    *now = score * CITED;
                    by.insert(doc, answer);
                }
            }
        }
        for answer in lowered {
            if let Some(score) = best.get_mut(&answer) {
                *score *= CORRECTED;
            }
        }
        let mut ranked: Vec<(f64, u32)> = best.into_iter().map(|(doc, score)| (score, doc)).collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(self.paths[a.1 as usize].cmp(&self.paths[b.1 as usize])));
        (ranked, by)
    }

    /// The ranking with the documents the question names first: those whose title, or file name without its extension,
    /// is the question itself. The words of a name are often common in the library, so the ranking alone can leave the
    /// document someone asks for by name behind every document that merely uses them. A passage is not a document.
    fn named_first(&self, question: &str, ranked: Vec<(f64, u32)>) -> Vec<(f64, u32)> {
        let named = |doc: u32| {
            let path = &self.paths[doc as usize];
            let name = file_name(path);
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            (same_name(stem, question) || same_name(&self.titles[doc as usize], question))
                && crate::passage::parse(path).is_none()
        };
        let best = ranked.first().map_or(1.0, |r| r.0);
        // Those the ranking already holds keep its order; the others follow by path.
        let (mut first, rest): (Vec<_>, Vec<_>) = ranked.into_iter().partition(|r| named(r.1));
        let held: HashSet<u32> = first.iter().map(|r| r.1).collect();
        first.extend((0..self.paths.len() as u32).filter(|doc| !held.contains(doc) && named(*doc)).map(|doc| (best, doc)));
        first.into_iter().map(|(_, doc)| (best, doc)).chain(rest).collect()
    }

    /// BM25 alone, or BM25 and the vector ranking fused with RRF when the library has vectors.
    /// No absolute similarity threshold: only the order of each ranking counts.
    /// The last part is every document that has a vector, nearest in meaning first (empty without vectors).
    fn ranked(
        &self,
        query: &str,
        found: &[Found<'_>],
        top: usize,
        given: Option<&crate::embed::Given>,
    ) -> (Vec<(f64, u32)>, &'static str, Value, Vec<u32>, Option<Vec<f32>>) {
        use crate::embed;
        let Some(url) = embed::url() else {
            return (self.rank(found, top), "lexical-bm25", json!({"status":"not_configured"}), Vec::new(), None);
        };
        let (covered, whole) = *self.covered.get_or_init(|| {
            let covered: BTreeSet<u32> = self.vectors.iter().map(|(doc, _)| *doc).collect();
            (covered.len(), crate::passage::covered(&self.paths, &covered))
        });
        if covered == 0 {
            return (self.rank(found, top), "lexical-bm25", json!({"status":"partial","documents":0}), Vec::new(), None);
        }
        let status = if whole { "ok" } else { "partial" };
        let failed = |e: String| json!({"status":"failed","error":e,"documents":covered});
        // A vector the central search made with this library's model is the question's vector here too;
        // one from another model, or of another length, is not, and the question is embedded here.
        let dimensions = self.vectors[0].1.len();
        let question = match given.filter(|(model, v)| *model == embed::model() && v.len() == dimensions) {
            Some((_, v)) => v.clone(),
            None => match embed::question(&url, embed::query_text(query)) {
                Ok(mut v) => v.remove(0),
                Err(e) => return (self.rank(found, top), "lexical-bm25", failed(e), Vec::new(), None),
            },
        };
        if question.len() != self.vectors[0].1.len() {
            let failed = failed("query and document vectors differ in length".into());
            return (self.rank(found, top), "lexical-bm25", failed, Vec::new(), None);
        }
        // SIMPLIFY: a linear scan; a vector index waits until a library is too large for it.
        let mut best = vec![f32::MIN; self.paths.len()];
        for (doc, v) in &self.vectors {
            let e = &mut best[*doc as usize];
            *e = e.max(dot(v, &question));
        }
        let mut by_vector: Vec<(f32, u32)> = best.into_iter().zip(0..).filter(|(s, _)| *s > f32::MIN).collect();
        by_vector.sort_by(|a, b| b.0.total_cmp(&a.0).then(self.paths[a.1 as usize].cmp(&self.paths[b.1 as usize])));
        let nearest: Vec<u32> = by_vector.iter().map(|(_, doc)| *doc).collect();
        let by_words: Vec<u32> = self.rank(found, CANDIDATES.max(top)).iter().map(|(_, doc)| *doc).collect();
        let mut ranked = fuse(&by_words, &nearest[..nearest.len().min(CANDIDATES)]);
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(self.paths[a.1 as usize].cmp(&self.paths[b.1 as usize])));
        ranked.truncate(top);
        (ranked, "hybrid-rrf", json!({"status":status,"documents":covered}), nearest, Some(question))
    }

    /// With `vector` the result also holds the question's vector (`query_vector`) when one was made.
    fn search(
        &self,
        reg: &Registry,
        key: &str,
        query: &str,
        words: &BTreeSet<String>,
        top: usize,
        vector: bool,
        given: Option<&crate::embed::Given>,
    ) -> Result<Value> {
        let found = self.found(words);
        let shelf = reg.shelf(key)?;
        // Extra candidates, because the versions of one document fold into one hit.
        let (ranked, engine, semantic, nearest, question) = self.ranked(query, &found, top.saturating_mul(3), given);
        // A filed answer brings the documents it was made from; their text is read once.
        let mut texts: HashMap<usize, (String, bool)> = HashMap::new();
        let mut stored: HashMap<String, Option<String>> = HashMap::new();
        let (ranked, cited_by) = self.cite(ranked, &found, &mut |answer| {
            let answer = answer as usize;
            let (text, changed) = self.original(reg, key, shelf.as_ref(), answer, &mut stored);
            let cited = sources(&self.paths[answer], &text);
            let correction = front(&text, "corrected_by");
            texts.insert(answer, (text, changed));
            (cited, correction)
        });
        let ranked = self.named_first(query, ranked);
        let mut hits: Vec<Value> = Vec::new();
        // Shelf originals among the hits that changed since the index.
        let mut stale: Vec<Value> = Vec::new();
        let mut families: HashMap<String, usize> = HashMap::new();
        // The families the librarian grouped on the shelf, for originals without family front matter.
        let shelf_families = crate::shelf_family::lookup(key);
        // The text of each hit, for the lines nearest the question.
        let mut kept: Vec<(usize, String)> = Vec::new();
        // One original shows its two nearest passages at most.
        let mut passages: HashMap<String, u8> = HashMap::new();
        for (at, &(score, ranked_doc)) in ranked.iter().enumerate() {
            let mut doc = ranked_doc as usize;
            // The texts of the next hits come together, a page of them at a time, with the version each stands for.
            if at % top.max(1) == 0 && shelf.is_some() {
                let next: Vec<usize> = ranked[at..].iter().take(top).map(|r| r.1 as usize).collect();
                let latest = next.iter().filter_map(|&doc| {
                    let path = &self.paths[doc];
                    let original = crate::passage::parse(path).map_or(path.as_str(), |(o, _, _)| o);
                    self.paths.binary_search(&shelf_families.get(original)?.0).ok()
                });
                let all: Vec<usize> = next.iter().copied().chain(latest).collect();
                self.keep_texts(key, all, &mut stored);
            }
            if let Some((original, _, _)) = crate::passage::parse(&self.paths[doc]) {
                let shown = passages.entry(original.to_owned()).or_insert(0);
                if *shown == 2 {
                    continue;
                }
                *shown += 1;
            }
            let (mut text, mut changed) =
                texts.remove(&doc).unwrap_or_else(|| self.original(reg, key, shelf.as_ref(), doc, &mut stored));
            let version = family(&text).or_else(|| {
                let path = &self.paths[doc];
                let original = crate::passage::parse(path).map_or(path.as_str(), |(o, _, _)| o);
                shelf_families.get(original).cloned()
            })
            .or_else(|| record_family(&text, &shelf_families));
            if let Some((latest, _)) = &version
                && let Some(&at) = families.get(latest)
            {
                if self.paths[doc] != *latest
                    && let Some(list) = hits[at]["other_versions"].as_array_mut()
                {
                    list.push(json!(self.paths[doc]));
                }
                continue;
            }
            if hits.len() == top {
                break;
            }
            let mut hit = json!({"path":self.paths[doc],"title":self.titles[doc],
                "score":(score * 1e6).round_ties_even() / 1e6});
            if let Some((latest, size)) = version {
                let mut others = Vec::new();
                if latest != self.paths[doc]
                    && let Ok(at) = self.paths.binary_search(&latest)
                {
                    others.push(json!(self.paths[doc]));
                    doc = at;
                    (text, changed) = self.original(reg, key, shelf.as_ref(), doc, &mut stored);
                    hit["path"] = json!(self.paths[doc]);
                    hit["title"] = json!(self.titles[doc]);
                }
                hit["versions"] = json!(size);
                hit["other_versions"] = json!(others);
                families.insert(latest, hits.len());
            }
            hit["excerpt"] = json!(text.chars().take(500).collect::<String>());
            if let Some((original, first, last)) = crate::passage::parse(&self.paths[doc]) {
                hit["original"] = json!(original);
                hit["lines"] = json!(format!("{first}-{last}"));
            }
            if changed {
                hit["changed"] = json!(true);
                stale.push(json!(self.paths[doc]));
            }
            let cited = sources(&self.paths[doc], &text);
            if !cited.is_empty() {
                hit["sources"] = json!(cited);
            }
            // A filed answer is what an agent wrote down, not an original: the hit says so.
            // It may say what it is (a decision, a proposal, an experiment's result) and which later answer
            // corrected it.
            if self.paths[doc].starts_with("queries/") {
                hit["filed"] = json!(true);
                if let Some(status) = front(&text, "status") {
                    hit["status"] = json!(status);
                }
                if let Some(by) = front(&text, "corrected_by") {
                    hit["corrected_by"] = json!(by);
                }
                if let Some(old) = front(&text, "corrects") {
                    hit["corrects"] = json!(old);
                }
            }
            if let Some(&answer) = cited_by.get(&ranked_doc) {
                hit["cited_by"] = json!(self.paths[answer as usize]);
            }
            hits.push(hit);
            kept.push((doc, text));
        }
        // The place inside the hits: their lines nearest the question in words. A passage's line is its original's.
        let texts: Vec<&str> = kept.iter().map(|(_, text)| text.as_str()).collect();
        let mut placed: BTreeSet<(String, usize)> = BTreeSet::new();
        let mut lines: Vec<Value> = Vec::new();
        for (at, line) in crate::passage::lines(query, &texts, crate::passage::shown_lines(top) * 2) {
            // A page's front matter (title, tags) repeats what the hit line already shows: the body is the place.
            if line <= front_matter_end(texts[at]) {
                continue;
            }
            let path = &self.paths[kept[at].0];
            let (path, number) = match crate::passage::parse(path) {
                Some((original, first, _)) if line > 2 => (original.to_owned(), first + line - 3),
                Some(_) => continue,
                None => (path.clone(), line),
            };
            if lines.len() < crate::passage::shown_lines(top) && placed.insert((path.clone(), number)) {
                let shown = crate::passage::shown(query, texts[at].lines().nth(line - 1).unwrap_or(""));
                lines.push(json!({"path":path,"line":number,"text":shown}));
            }
        }
        // The place by meaning: in each first hit, the lines of its part nearest the question's vector. A document
        // with one vector longer than a part carries an imported whole-document vector, which names no place.
        if let Some(question) = question.as_deref() {
            for (doc, text) in kept.iter().take(MEANING_HITS) {
                // A passage's lines are its original's, after the two of its heading.
                let passage = crate::passage::parse(&self.paths[*doc]).map(|(original, first, _)| (original, first));
                let (path, first) = passage.unwrap_or((&self.paths[*doc], 3));
                let parts: Vec<&Vec<f32>> =
                    self.vectors.iter().filter(|(d, _)| *d as usize == *doc).map(|(_, v)| v).collect();
                if parts.is_empty() || (parts.len() == 1 && text.chars().count() > crate::vectors::PART) {
                    continue;
                }
                let similarity = |v: &Vec<f32>| dot(v, question);
                let best = (0..parts.len()).max_by(|&a, &b| similarity(parts[a]).total_cmp(&similarity(parts[b])));
                let Some(best) = best else { continue };
                for line in crate::passage::part_lines(text, crate::vectors::PART, best, MEANING_LINES) {
                    let heading = (passage.is_some() && line <= 2) || line <= front_matter_end(text);
                    if !heading && placed.insert((path.to_owned(), line + first - 3)) {
                        let shown = crate::passage::shown(query, text.lines().nth(line - 1).unwrap_or(""));
                        lines.push(json!({"path":path,"line":line + first - 3,"text":shown}));
                    }
                }
            }
        }
        // How far each hit is from the question in meaning: one minus the cosine of its nearest part, so that a
        // library reading this one can leave out hits farther than its limit (`maxd`). Without vectors no hit has it.
        if let Some(question) = question.as_deref() {
            let mut best: HashMap<usize, f32> = kept.iter().map(|(doc, _)| (*doc, f32::MIN)).collect();
            for (doc, v) in &self.vectors {
                if let Some(b) = best.get_mut(&(*doc as usize)) {
                    *b = b.max(dot(v, question));
                }
            }
            for (hit, (doc, _)) in hits.iter_mut().zip(&kept) {
                if let Some(&s) = best.get(doc).filter(|s| **s > f32::MIN) {
                    hit["distance"] = json!(((1.0 - f64::from(s)) * 1e3).round() / 1e3);
                }
            }
        }
        let catalog: Vec<Value> = self
            .catalog(&found, &reg.cards(key), &nearest)
            .into_iter()
            .map(|doc| {
                let shown: String = self.summaries[doc].chars().take(crate::local::SHOWN).collect();
                json!({"path":self.paths[doc],"title":self.titles[doc],"summary":shown})
            })
            .collect();
        let empty = hits.is_empty();
        let mut result = json!({"library":key,"engine":engine,"semantic":semantic,
            "indexed_at":self.state.indexed_at,"catalog":catalog,"hits":hits});
        if !lines.is_empty() {
            result["lines"] = json!(lines);
        }
        if vector && let Some(question) = question {
            result["query_vector"] = json!(question);
        }
        if !stale.is_empty() {
            result["stale"] = json!(stale);
            crate::librarian::request();
        }
        if empty {
            let korean_query = words.iter().any(|w| w.chars().any(hangul));
            result["hint"] = json!(if korean_query && !self.korean {
                "The library's documents contain no Korean words, and search matches words, not meanings. Search again with words in the documents' language."
            } else {
                "No document contains these words. Search matches words, not meanings, so try the words the documents use, or fewer words."
            });
        }
        Ok(result)
    }

    /// The paths and rounded scores of the first ten hits for a question.
    fn top_paths(&self, question: &str) -> Vec<(String, f64)> {
        let words: BTreeSet<String> = words(question).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let found = self.found(&words);
        self.rank(&found, 10)
            .into_iter()
            .map(|(score, doc)| {
                (self.paths[doc as usize].clone(), (score * 1e6).round_ties_even() / 1e6)
            })
            .collect()
    }

    /// Up to `n` questions: the titles of documents spread over the library.
    fn questions(&self, n: usize) -> Vec<String> {
        let mut questions: Vec<String> = Vec::new();
        for i in 0..n {
            let Some(title) = self.titles.get(i * self.titles.len() / n) else {
                continue;
            };
            if words(title).next().is_some() && !questions.contains(title) {
                questions.push(title.clone());
            }
        }
        questions
    }

    /// The same index without some documents, so two versions can be compared on the documents
    /// both hold the same: a page that changed in between shifts every score.
    fn without(self, drop: &HashSet<String>) -> Index {
        if drop.is_empty() {
            return self;
        }
        let mut ids = vec![None; self.paths.len()];
        let mut paths = Vec::new();
        let mut parts: [Vec<String>; 3] = Default::default();
        let mut lengths = Vec::new();
        for (doc, path) in self.paths.into_iter().enumerate() {
            if drop.contains(&path) {
                continue;
            }
            ids[doc] = Some(paths.len() as u32);
            paths.push(path);
            parts[0].push(self.titles[doc].clone());
            parts[1].push(self.summaries[doc].clone());
            parts[2].push(self.hashes[doc].clone());
            lengths.push(self.lengths[doc]);
        }
        let mut postings = BTreeMap::new();
        for (word, docs) in self.postings {
            let docs: Vec<(u32, u32)> =
                docs.into_iter().filter_map(|(doc, freq)| ids[doc as usize].map(|id| (id, freq))).collect();
            if !docs.is_empty() {
                postings.insert(word, docs);
            }
        }
        let state = IndexState { documents: paths.len() as u64, ..self.state };
        Index::from_parts(state, paths, parts, lengths, postings)
    }
}

#[derive(Default)]
struct Slot {
    current: Option<Arc<Index>>,
    loading: Option<(String, JoinHandle<Result<Option<Index>>>)>,
    /// The changes being read for the index with this version, and then those that wait for searches to let it go.
    changing: Option<(String, JoinHandle<Result<Option<Changes>>>)>,
    changes: Option<(String, Changes)>,
    /// The version that was too far from the loaded index to take in: it is loaded whole.
    whole: Option<String>,
}

impl Slot {
    /// True while the first index of this library is still loading: nothing can be searched yet.
    fn first_load(&mut self) -> bool {
        if self.loading.as_ref().is_some_and(|(_, handle)| handle.is_finished()) {
            let (_, handle) = self.loading.take().unwrap();
            // A failed load is reported by the next search, which loads again.
            if let Ok(Ok(Some(index))) = handle.join() {
                self.current = Some(Arc::new(index));
            }
        }
        self.current.is_none() && self.loading.is_some()
    }

    /// Take the documents written since the loaded index into it, so a search finds them without a whole load. True while
    /// that is under way. The changes are read on their own thread and taken in when no search holds the index.
    fn catch_up(&mut self, key: &str, state: &IndexState) -> bool {
        if self.changing.as_ref().is_some_and(|(_, handle)| handle.is_finished()) {
            let (base, handle) = self.changing.take().unwrap();
            match handle.join() {
                Ok(Ok(Some(changes))) => self.changes = Some((base, changes)),
                _ => self.whole = Some(state.indexed_at.clone()),
            }
        }
        let Some(current) = &mut self.current else { return false };
        let loaded = version(&current.state);
        // A whole load that ended meanwhile gave another index.
        self.changes.take_if(|(base, _)| *base != loaded);
        if self.changes.is_some() {
            let Some(index) = Arc::get_mut(current) else { return true };
            let (_, changes) = self.changes.take().unwrap();
            if index.take(changes).is_err() {
                self.whole = Some(state.indexed_at.clone());
                return false;
            }
        }
        if current.state.indexed_at == state.indexed_at || self.whole.as_ref() == Some(&state.indexed_at) {
            return false;
        }
        if self.changing.is_none() {
            let (index, key) = (current.clone(), key.to_owned());
            self.changing = Some((version(&current.state), std::thread::spawn(move || index.changes(&key))));
        }
        true
    }

    /// Whether the version is loaded whole: there is no index yet, its vectors changed, or it is too far away.
    fn needs_load(&self, state: &IndexState) -> bool {
        self.current.as_ref().is_none_or(|index| index.state.vectors_at != state.vectors_at)
            || self.whole.as_ref() == Some(&state.indexed_at)
    }

    /// Starts loading `wanted` unless that version is loaded or a load is running. A running load is kept even
    /// when the index moved on since it started: on a slow disk a load started again at each new version never
    /// ends while the librarian writes versions, and each load left behind goes on reading. One load at a time;
    /// the next starts when it ends.
    fn want(&mut self, wanted: &str, start: impl FnOnce() -> JoinHandle<Result<Option<Index>>>) {
        let fresh = self.current.as_ref().is_some_and(|index| version(&index.state) == wanted);
        if !fresh && self.loading.is_none() {
            self.loading = Some((wanted.to_owned(), start()));
        }
    }
}

/// A loaded index is current while neither the index nor the library's vectors changed.
fn version(state: &IndexState) -> String {
    format!("{}|{}", state.indexed_at, state.vectors_at)
}

fn start_load(key: &str) -> JoinHandle<Result<Option<Index>>> {
    let key = key.to_owned();
    std::thread::spawn(move || Index::load(&key))
}

/// The room's indexes, by library. The lock is held only to take an index or a finished load, never while a search
/// reads, waits or ranks.
#[derive(Default)]
pub(crate) struct SearchRoom {
    slots: Mutex<HashMap<String, Slot>>,
}

impl SearchRoom {
    fn slots(&self) -> MutexGuard<'_, HashMap<String, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start loading every library that has an index, so the first search need not wait.
    pub(crate) fn preload(&self, config: &Path) {
        let Ok(reg) = Registry::open(config) else {
            return;
        };
        if reg.simple() != Ok(true) {
            return;
        }
        for key in reg.rows.keys() {
            if let Ok(Some(state)) = index_store::state(key) {
                self.slots().entry(key.clone()).or_default().loading = Some((version(&state), start_load(key)));
            }
        }
    }

    /// The libraries whose first index is still loading. The room is not ready while there are any, so a
    /// health check that passes means searches are answered.
    pub(crate) fn loading(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .slots()
            .iter_mut()
            .filter_map(|(key, slot)| slot.first_load().then(|| key.clone()))
            .collect();
        keys.sort();
        keys
    }

    pub(crate) fn search(
        &self,
        config: &Path,
        key: &str,
        query: &str,
        top: usize,
        vector: bool,
        given: Option<&crate::embed::Given>,
    ) -> Result<Value> {
        let reg = Registry::open(config)?;
        if !reg.simple()? {
            return Err("registry requires the policy-aware search".into());
        }
        let words: BTreeSet<String> = words(query).collect();
        if words.is_empty() {
            return Err("query must contain a word".into());
        }
        let roots = reg.roots(key)?;
        let matching = |state: &IndexState| state.root == roots.0 && state.shelf_root == roots.1;
        let state = index_store::state(key)?.ok_or(MISSING)?;
        if !matching(&state) {
            return Err(MISMATCH.into());
        }
        let wanted = version(&state);
        // Take a finished load and what changed since; wait a little for either in progress, then answer from what is
        // loaded.
        let started = Instant::now();
        let mut failure = None;
        let index = loop {
            // The index a finished load replaces is let go after the lock: freeing a large one takes a while.
            let mut replaced = None;
            let mut slots = self.slots();
            let slot = slots.entry(key.to_owned()).or_default();
            if slot.loading.as_ref().is_some_and(|(_, handle)| handle.is_finished()) {
                let (_, handle) = slot.loading.take().unwrap();
                match handle.join() {
                    // A load that started before a newer version answers now; what changed since is taken in below.
                    Ok(Ok(Some(index))) => replaced = slot.current.replace(Arc::new(index)),
                    Ok(Ok(None)) => failure = Some(MISSING.to_string()),
                    Ok(Err(e)) => failure = Some(e),
                    Err(_) => failure = Some("index load failed".to_string()),
                }
            }
            let behind = slot.catch_up(key, &state);
            if failure.is_none() && slot.needs_load(&state) {
                slot.want(&wanted, || start_load(key));
            }
            let fresh = slot.current.as_ref().is_some_and(|index| version(&index.state) == wanted);
            let wait = if behind { CHANGES_WAIT } else { LOAD_WAIT };
            let done = fresh || !behind && slot.loading.is_none() || started.elapsed() >= wait;
            let current = slot.current.clone();
            drop(slots);
            drop(replaced);
            if done {
                break current;
            }
            drop(current);
            std::thread::sleep(Duration::from_millis(5));
        };
        let index = match (index, failure) {
            (Some(index), _) => index,
            (None, Some(e)) => return Err(e),
            (None, None) => {
                return Err("the search room is still loading the index; search again in a few seconds".into());
            }
        };
        if !matching(&index.state) {
            return Err(MISMATCH.into());
        }
        index.search(&reg, key, query, &words, top, vector, given)
    }
}

/// Earlier releases kept the index in a JSON file beside the registry. Once the database holds the
/// index, the librarian compares five questions on both, over the pages both indexes hold the same
/// (pages added, removed or changed since the file was written are left out of both). When all
/// agree the file is removed; otherwise it stays and the journal lists the questions that differ.
pub fn retire_json(config: &Path, key: &str) -> Result<Option<Value>> {
    let reg = Registry::open(config)?;
    if !reg.simple()? {
        return Ok(None);
    }
    let file = reg.index_path(key);
    if !file.is_file() || index_store::state(key)?.is_none() {
        return Ok(None);
    }
    let unreadable = |e: String| {
        Ok(Some(json!({"compared":0,"removed":false,
            "index_mismatch":[format!("old index unreadable: {e}")]})))
    };
    let earlier = match old_hashes(&file) {
        Ok(hashes) => hashes,
        Err(e) => return unreadable(e),
    };
    let current = index_store::hashes(key)?;
    let changed: HashSet<String> = earlier
        .iter()
        .filter(|(path, hash)| current.get(*path) != Some(*hash))
        .map(|(path, _)| path.clone())
        .chain(current.keys().filter(|path| !earlier.contains_key(*path)).cloned())
        .collect();
    drop((earlier, current));
    let Some(new) = Index::load(key)? else {
        return Ok(None);
    };
    let new = new.without(&changed);
    let questions = new.questions(5);
    let fresh: Vec<_> = questions.iter().map(|q| new.top_paths(q)).collect();
    drop(new);
    if questions.is_empty() {
        return Ok(Some(json!({"compared":0,"removed":false,"changed_since_json":changed.len(),
            "index_mismatch":["no page is the same in both indexes"]})));
    }
    let old = match old_index(&file) {
        Ok(index) => index.without(&changed),
        Err(e) => return unreadable(e),
    };
    let differ: Vec<&String> = questions
        .iter()
        .zip(&fresh)
        .filter(|(q, f)| old.top_paths(q) != **f)
        .map(|(q, _)| q)
        .collect();
    if !differ.is_empty() {
        return Ok(Some(json!({"compared":questions.len(),"removed":false,
            "changed_since_json":changed.len(),"index_mismatch":differ})));
    }
    fs::remove_file(&file).map_err(|e| e.to_string())?;
    Ok(Some(json!({"compared":questions.len(),"removed":true,"changed_since_json":changed.len()})))
}

/// The hash of each document's text in the JSON file of earlier releases, as the database keeps it.
fn old_hashes(file: &Path) -> Result<HashMap<String, String>> {
    let input = fs::File::open(file).map_err(|e| e.to_string())?;
    let mut json = Json {
        input: std::io::BufReader::with_capacity(1 << 16, input),
    };
    let mut hashes = HashMap::new();
    json.object(&mut |json, key| match key.as_str() {
        "documents" => json.object(&mut |json, path| {
            let text = json.text_or_null()?.unwrap_or_default();
            hashes.insert(path, format!("{:x}", Sha256::digest(text.as_bytes())));
            Ok(())
        }),
        _ => json.skip(),
    })?;
    Ok(hashes)
}

/// Reads the JSON index file one value at a time, so its document text never sits in memory.
struct Json<R: BufRead> {
    input: R,
}

const BAD_JSON: &str = "invalid JSON";

impl<R: BufRead> Json<R> {
    fn peek(&mut self) -> Result<Option<u8>> {
        Ok(self.input.fill_buf().map_err(|e| e.to_string())?.first().copied())
    }
    fn bump(&mut self) -> Result<u8> {
        let byte = self.peek()?.ok_or(BAD_JSON)?;
        self.input.consume(1);
        Ok(byte)
    }
    fn space(&mut self) -> Result<()> {
        while self.peek()?.is_some_and(|b| b.is_ascii_whitespace()) {
            self.input.consume(1);
        }
        Ok(())
    }
    fn expect(&mut self, want: u8) -> Result<()> {
        self.space()?;
        if self.bump()? == want {
            Ok(())
        } else {
            Err(BAD_JSON.into())
        }
    }
    fn hex4(&mut self) -> Result<u32> {
        let mut value = 0;
        for _ in 0..4 {
            value = value * 16 + char::from(self.bump()?).to_digit(16).ok_or(BAD_JSON)?;
        }
        Ok(value)
    }
    fn string(&mut self) -> Result<String> {
        self.expect(b'"')?;
        let mut out = Vec::new();
        loop {
            match self.bump()? {
                b'"' => break,
                b'\\' => match self.bump()? {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    b'/' => out.push(b'/'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'u' => {
                        let mut code = self.hex4()?;
                        if (0xD800..0xDC00).contains(&code) {
                            if self.bump()? != b'\\' || self.bump()? != b'u' {
                                return Err(BAD_JSON.into());
                            }
                            let low = self.hex4()?;
                            if !(0xDC00..0xE000).contains(&low) {
                                return Err(BAD_JSON.into());
                            }
                            code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                        }
                        let c = char::from_u32(code).ok_or(BAD_JSON)?;
                        out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                    }
                    _ => return Err(BAD_JSON.into()),
                },
                byte => out.push(byte),
            }
        }
        String::from_utf8(out).map_err(|_| BAD_JSON.into())
    }
    fn number(&mut self) -> Result<u64> {
        self.space()?;
        let mut value: u64 = 0;
        let mut digits = 0;
        while let Some(b) = self.peek()?.filter(u8::is_ascii_digit) {
            value = value
                .checked_mul(10)
                .and_then(|v| v.checked_add(u64::from(b - b'0')))
                .ok_or(BAD_JSON)?;
            digits += 1;
            self.input.consume(1);
        }
        if digits == 0 {
            Err(BAD_JSON.into())
        } else {
            Ok(value)
        }
    }
    fn text_or_null(&mut self) -> Result<Option<String>> {
        self.space()?;
        if self.peek()? == Some(b'"') {
            return self.string().map(Some);
        }
        self.skip()?;
        Ok(None)
    }
    /// Skip one value of any kind.
    fn skip(&mut self) -> Result<()> {
        self.space()?;
        match self.peek()?.ok_or(BAD_JSON)? {
            b'"' => {
                self.string()?;
            }
            b'{' => self.object(&mut |json, _| json.skip())?,
            b'[' => {
                self.bump()?;
                self.space()?;
                if self.peek()? == Some(b']') {
                    self.bump()?;
                    return Ok(());
                }
                loop {
                    self.skip()?;
                    self.space()?;
                    match self.bump()? {
                        b',' => continue,
                        b']' => break,
                        _ => return Err(BAD_JSON.into()),
                    }
                }
            }
            _ => {
                while self
                    .peek()?
                    .is_some_and(|b| !matches!(b, b',' | b'}' | b']') && !b.is_ascii_whitespace())
                {
                    self.input.consume(1);
                }
            }
        }
        Ok(())
    }
    fn object(&mut self, each: &mut dyn FnMut(&mut Self, String) -> Result<()>) -> Result<()> {
        self.expect(b'{')?;
        self.space()?;
        if self.peek()? == Some(b'}') {
            self.bump()?;
            return Ok(());
        }
        loop {
            let key = self.string()?;
            self.expect(b':')?;
            each(self, key)?;
            self.space()?;
            match self.bump()? {
                b',' => continue,
                b'}' => return Ok(()),
                _ => return Err(BAD_JSON.into()),
            }
        }
    }
}

/// An index from the JSON file of earlier releases, without document text.
fn old_index(file: &Path) -> Result<Index> {
    fn id(ids: &mut HashMap<String, u32>, paths: &mut Vec<String>, path: String) -> u32 {
        if let Some(&id) = ids.get(&path) {
            return id;
        }
        let id = paths.len() as u32;
        ids.insert(path.clone(), id);
        paths.push(path);
        id
    }
    let input = fs::File::open(file).map_err(|e| e.to_string())?;
    let mut json = Json {
        input: std::io::BufReader::with_capacity(1 << 16, input),
    };
    let mut ids = HashMap::new();
    let mut paths = Vec::new();
    let mut lengths = HashMap::new();
    let mut postings: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    let (mut root, mut shelf, mut indexed_at, mut version) = (None, None, None, 0);
    json.object(&mut |json, key| match key.as_str() {
        "documents" => json.object(&mut |json, path| {
            id(&mut ids, &mut paths, path);
            json.skip()
        }),
        "counts" => json.object(&mut |json, path| {
            let doc = id(&mut ids, &mut paths, path);
            json.object(&mut |json, word| {
                let freq = u32::try_from(json.number()?).map_err(|_| BAD_JSON)?;
                postings.entry(word).or_default().push((doc, freq));
                Ok(())
            })
        }),
        "lengths" => json.object(&mut |json, path| {
            let doc = id(&mut ids, &mut paths, path);
            lengths.insert(doc, json.number()?);
            Ok(())
        }),
        "root" => json.text_or_null().map(|v| root = v),
        "shelf_root" => json.text_or_null().map(|v| shelf = v),
        "indexed_at" => json.text_or_null().map(|v| indexed_at = v),
        "version" => json.number().map(|v| version = v),
        _ => json.skip(),
    })?;
    if version != 1 || lengths.len() != paths.len() {
        return Err(INVALID.into());
    }
    let lengths = (0..paths.len() as u32).map(|doc| lengths[&doc]).collect();
    let empty = vec![String::new(); paths.len()];
    let state = IndexState {
        root: root.unwrap_or_default(),
        shelf_root: shelf.unwrap_or_default(),
        indexed_at: indexed_at.unwrap_or_default(),
        documents: paths.len() as u64,
        vectors_at: String::new(),
    };
    Ok(Index::from_parts(
        state,
        paths,
        [empty.clone(), empty.clone(), empty],
        lengths,
        postings,
    ))
}

/// One version of a document names its family in its front matter: `family_latest` is the path of
/// the family's latest version and `family_size` how many versions it has. Whoever groups the
/// versions (by content and file name) writes these; a search shows each family once, as its latest.
/// The documents a filed answer names as its sources, as `save --refs` wrote them under the page's sources heading.
fn sources(path: &str, text: &str) -> Vec<String> {
    if !path.starts_with("queries/") {
        return Vec::new();
    }
    let Some((_, tail)) = text.split_once("\n## 검색 결과\n") else {
        return Vec::new();
    };
    let section = tail.split("\n## ").next().unwrap_or_default();
    section
        .split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "근거 미기록")
        .map(str::to_owned)
        .collect()
}

/// A page's front matter value for `key`, when it has one. A filed answer says what it is with `status` and names
/// the later answer that corrected it with `corrected_by`.
fn front(text: &str, key: &str) -> Option<String> {
    let rest = text.strip_prefix("---\n")?;
    let head = &rest[..rest.find("\n---")?];
    head.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .map(|v| v.trim().trim_matches(['"', '\'']).trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Whether a name is the question itself, whatever its case and the marks between its words.
fn same_name(name: &str, question: &str) -> bool {
    let plain = |s| str::chars(s).filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase);
    plain(question).next().is_some() && plain(name).eq(plain(question))
}

/// A path's file name, without a shelf prefix or folders.
fn file_name(path: &str) -> &str {
    let path = path.strip_prefix("shelf:").unwrap_or(path);
    path.rsplit('/').next().unwrap_or(path)
}

/// A bibliographic record names its original in `shelf:`; the families the librarian grouped know that original.
fn record_family(text: &str, families: &HashMap<String, (String, u64)>) -> Option<(String, u64)> {
    families.get(&front(text, "shelf")?).cloned()
}

fn family(text: &str) -> Option<(String, u64)> {
    let rest = text.strip_prefix("---\n")?;
    let head = &rest[..rest.find("\n---")?];
    let (mut latest, mut size) = (None, 1);
    for line in head.lines() {
        if let Some(v) = line.strip_prefix("family_latest:") {
            latest = Some(v.trim().trim_matches(['"', '\'']).to_owned());
        } else if let Some(v) = line.strip_prefix("family_size:") {
            size = v.trim().parse().unwrap_or(1);
        }
    }
    latest.filter(|l| !l.is_empty()).map(|l| (l, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_of_one_ranking_stays_above_a_document_in_the_middle_of_both() {
        // Document 1 is first by words and unknown to the vectors; document 9 is sixth in both rankings.
        let by_words = [1, 2, 3, 4, 5, 9];
        let by_meaning = [10, 11, 12, 13, 14, 9];
        let score = |doc: u32| fuse(&by_words, &by_meaning).into_iter().find(|(_, d)| *d == doc).map(|(s, _)| s).unwrap();
        assert!(score(1) > score(9), "first of one ranking: {} against sixth of both: {}", score(1), score(9));
        assert!(score(9) > score(5), "a document in both rankings stays above its neighbour in one");
    }

    #[test]
    fn the_room_names_a_library_whose_first_index_still_loads() {
        let room = SearchRoom::default();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        room.slots().entry("main".into()).or_default().want("v1", move || {
            std::thread::spawn(move || -> Result<Option<Index>> {
                let _ = rx.recv();
                Ok(None)
            })
        });
        assert_eq!(room.loading(), ["main"]);
        tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !room.loading().is_empty() {
            assert!(Instant::now() < deadline, "the finished load was not taken");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn sums_side_by_side_are_the_dot_product() {
        for n in [0, 1, 7, 8, 9, 24, 27] {
            let (a, b): (Vec<f32>, Vec<f32>) = (0..n).map(|i| (i as f32, (i % 5) as f32)).unzip();
            assert_eq!(dot(&a, &b), a.iter().zip(&b).map(|(x, y)| x * y).sum::<f32>(), "{n}");
        }
    }

    #[test]
    fn a_running_load_is_kept_when_the_index_moves_on() {
        let slow = || std::thread::spawn(|| -> Result<Option<Index>> {
            std::thread::sleep(Duration::from_millis(200));
            Ok(None)
        });
        let mut slot = Slot::default();
        slot.want("v1", slow);
        // The librarian writes v2 while v1 still loads: v1 goes on and no second load starts.
        slot.want("v2", || panic!("a second load started while one was running"));
        assert_eq!(slot.loading.as_ref().map(|(at, _)| at.as_str()), Some("v1"));
        let (_, handle) = slot.loading.take().unwrap();
        handle.join().unwrap().unwrap();
        slot.want("v2", slow);
        assert_eq!(slot.loading.as_ref().map(|(at, _)| at.as_str()), Some("v2"), "the newer version loads next");
    }

    #[test]
    fn a_filed_answer_names_its_sources() {
        let page = "## 질문\n\nq\n\n## 답변\n\na\n\n## 검색 결과\n\none.md, two.md\nshelf:three.pdf\n";
        assert_eq!(sources("queries/x.md", page), ["one.md", "two.md", "shelf:three.pdf"]);
        assert!(sources("queries/x.md", "a\n\n## 검색 결과\n\n근거 미기록\n").is_empty());
        assert!(sources("queries/x.md", "an answer without the section").is_empty());
        assert!(sources("entities/x.md", page).is_empty(), "only a filed answer has sources");
    }

    #[test]
    fn a_filed_answer_brings_the_original_it_names_right_after_it() {
        let paths = ["entities/other.md", "queries/answer.md", "shelf:research/talk/original.md", "y/twin.md", "z/twin.md"];
        let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        let n = paths.len();
        let parts = [vec![String::new(); n], vec![String::new(); n], vec![String::new(); n]];
        let index = Index::from_parts(IndexState::default(), paths, parts, vec![1; n], BTreeMap::new());
        // The answer is first, another page second; the original the answer names is not among the ranked at all.
        let ranked = vec![(0.5, 1), (0.34, 0)];
        let mut cited = |doc: u32| {
            assert_eq!(doc, 1, "only a filed answer is asked for its sources");
            (vec!["original.md".to_owned(), "twin.md".to_owned(), "not-in-the-library.md".to_owned()], None)
        };
        let (ranked, by) = index.cite(ranked, &[], &mut cited);
        let order: Vec<u32> = ranked.iter().map(|(_, doc)| *doc).collect();
        assert_eq!(order, [1, 2, 0], "the original follows the answer that names it");
        assert_eq!(by.get(&2), Some(&1));
        assert!(by.get(&0).is_none(), "a document no answer raised names no answer");
        // A file name two documents share names the one the question's words score highest, neither when they
        // score none of them, and the first path when they score both alike.
        let none = |_: u32| 0.0;
        assert_eq!(index.named("twin.md", &none), None);
        assert_eq!(index.named("twin.md", &|doc| if doc == 4 { 2.0 } else { 1.0 }), Some(4));
        assert_eq!(index.named("twin.md", &|_| 1.0), Some(3));
        assert_eq!(index.named("z/twin.md", &none), Some(4));
        assert_eq!(index.named("research/talk/original.md", &none), Some(2));
    }

    #[test]
    fn a_name_two_copies_share_raises_the_copy_the_question_words_score() {
        let paths = ["entities/laws/rule.md", "laws/w/rule.md", "queries/answer.md"];
        let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        let n = paths.len();
        let parts = [vec![String::new(); n], vec![String::new(); n], vec![String::new(); n]];
        let postings = BTreeMap::from([("meeting".to_owned(), vec![(1, 2), (2, 1)])]);
        let index = Index::from_parts(IndexState::default(), paths, parts, vec![1; n], postings);
        let words = BTreeSet::from(["meeting".to_owned()]);
        let found = index.found(&words);
        // The answer names the rule by its file name alone, which two copies share; only one holds the word.
        let (ranked, by) = index.cite(vec![(0.5, 2)], &found, &mut |_| (vec!["rule.md".to_owned()], None));
        let order: Vec<u32> = ranked.iter().map(|(_, doc)| *doc).collect();
        assert_eq!(order, [2, 1], "the copy the question's words score follows the answer");
        assert_eq!(by.get(&1), Some(&2));
    }

    #[test]
    fn a_filed_answer_says_what_it_is_and_what_corrected_it() {
        let page = "---\ntitle: \"q\"\nstatus: decision\ncorrected_by: \"queries/new.md\"\n---\n\nbody\nstatus: not front matter";
        assert_eq!(front(page, "status").as_deref(), Some("decision"));
        assert_eq!(front(page, "corrected_by").as_deref(), Some("queries/new.md"));
        assert_eq!(front("---\ntitle: x\n---\nstatus: in the body", "status"), None);
        assert_eq!(front("---\nstatus: \n---\n", "status"), None);
        assert_eq!(front("---\nstatus_note: x\n---\n", "status"), None);
        assert_eq!(front("no front matter", "status"), None);
    }

    #[test]
    fn a_corrected_answer_gives_its_place_to_the_answer_that_corrects_it() {
        let paths: Vec<String> =
            ["entities/source.md", "queries/new.md", "queries/old.md"].iter().map(|p| (*p).to_owned()).collect();
        let n = paths.len();
        let parts = [vec![String::new(); n], vec![String::new(); n], vec![String::new(); n]];
        let index = Index::from_parts(IndexState::default(), paths, parts, vec![1; n], BTreeMap::new());
        // Only the old answer matches the question; a later answer, not among the ranked, corrected it.
        let ranked = vec![(0.5, 2)];
        let mut cited = |doc: u32| {
            assert_eq!(doc, 2);
            (vec!["source.md".to_owned()], Some("queries/new.md".to_owned()))
        };
        let (ranked, by) = index.cite(ranked, &[], &mut cited);
        assert_eq!(ranked[0], (0.5, 1), "the correction shows where the corrected answer was");
        assert_eq!(ranked[1], (0.25, 2), "the corrected answer stays, below it");
        assert_eq!(ranked[2].1, 0);
        assert!((ranked[2].0 - 0.25 * CITED).abs() < 1e-12, "its source is raised from the lowered score");
        assert_eq!(by.get(&0), Some(&2));
    }

    #[test]
    fn a_version_names_its_family_in_front_matter() {
        let older = "---\ntitle: \"plan\"\nfamily_latest: \"entities/a/plan_final.md\"\nfamily_size: 3\n---\nbody";
        assert_eq!(family(older), Some(("entities/a/plan_final.md".into(), 3)));
        assert_eq!(family("---\ntitle: x\n---\nfamily_latest: not front matter"), None);
        assert_eq!(family("no front matter"), None);
        assert_eq!(family("---\nfamily_latest: \n---\n"), None);
        assert_eq!(family("---\nfamily_latest: p.md\n---\n"), Some(("p.md".into(), 1)));
    }

    #[test]
    fn the_json_reader_handles_escapes_nesting_and_null() {
        // The escapes are joined from pieces: a backslash, then u and four hex digits.
        let u = |hex: &str| format!("\\u{hex}");
        let text = format!(r#"{{"a":"x\"{}{}{}","b":[1,{{"c":null}}],"d":null,"e":12}}"#, u("00e9"), u("d83d"), u("de00"));
        let mut json = Json { input: text.as_bytes() };
        let mut seen = Vec::new();
        json.object(&mut |json, key| {
            match key.as_str() {
                "a" => seen.push(json.string()?),
                "d" => seen.push(format!("{:?}", json.text_or_null()?)),
                "e" => seen.push(json.number()?.to_string()),
                _ => json.skip()?,
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, ["x\"é😀", "None", "12"]);
    }
}

#[cfg(test)]
mod record_family_tests {
    use super::*;

    #[test]
    fn a_record_finds_the_family_of_its_original() {
        let families = HashMap::from([("shelf:a/x.pdf".to_owned(), ("shelf:a/x.hwp".to_owned(), 2))]);
        assert_eq!(record_family("---\nshelf: \"shelf:a/x.pdf\"\n---\nbody", &families), Some(("shelf:a/x.hwp".to_owned(), 2)));
        assert_eq!(record_family("---\ntitle: x\n---\n", &families), None);
    }
}

/// The last line of a page's front matter (the block between a first line `---` and the next `---`), 0 without one.
fn front_matter_end(text: &str) -> usize {
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return 0;
    }
    lines.position(|l| l.trim_end() == "---").map_or(0, |at| at + 2)
}
