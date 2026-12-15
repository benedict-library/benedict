//! Link candidates: wiki pages near in meaning that do not link to each other. The librarian lists them in its
//! cycle row and edits nothing; a person or an agent decides whether to link them.
//! `LIBRARY_LINK_CANDIDATES` is how many of the most recently changed pages one cycle looks at (none by default).
use crate::local::EvaluationCorpus;
use serde_json::{Value, json};
use std::path::Path;

/// The pages near one page that are suggested at most.
const NEAR: usize = 3;

/// How many pages a cycle looks at, when the setting asks for any.
pub(crate) fn pages() -> usize {
    std::env::var("LIBRARY_LINK_CANDIDATES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

/// A path's file name without its extension: what a wiki link names.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// A wiki page that is a page of knowledge: not a shelf original and not a filed answer.
pub(crate) fn page(path: &str) -> bool {
    !path.starts_with("shelf:") && !path.starts_with("queries/")
}

/// The hits near a page that the page does not name yet, nearest first.
fn unlinked<'a>(path: &str, text: &str, hits: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    hits.filter(|hit| *hit != path && page(hit) && !text.contains(stem(hit))).take(NEAR).collect()
}

/// For each of the most recently changed pages: the pages a search for its title finds that it does not link to.
pub(crate) fn candidates(config: &Path, key: &str, pages: usize) -> Result<Value, String> {
    let corpus = EvaluationCorpus::open(config, Some(key))?;
    let mut found = Vec::new();
    let recent = corpus.recent(pages, &page)?;
    for path in &recent {
        let Some(text) = corpus.read(path).ok().and_then(|v| v["text"].as_str().map(str::to_owned)) else {
            continue;
        };
        let title = text.lines().find_map(|l| l.strip_prefix("# ")).unwrap_or(stem(path)).to_owned();
        let Ok(result) = corpus.search(&title, NEAR * 4) else {
            continue;
        };
        let hits = result["hits"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let near = unlinked(path, &text, hits.iter().filter_map(|h| h["path"].as_str()));
        if !near.is_empty() {
            found.push(json!({"page":path,"near":near}));
        }
    }
    Ok(json!({"pages":recent.len(),"candidates":found}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_near_page_is_suggested_only_when_the_page_does_not_name_it() {
        let text = "# 층위\n\n관련: [[강변_조사_방법]]\n";
        let hits = ["concepts/층위.md", "concepts/강변_조사_방법.md", "queries/example.md", "shelf:research/talk.md", "entities/관측_기록.md"];
        assert_eq!(unlinked("concepts/층위.md", text, hits.into_iter()), ["entities/관측_기록.md"]);
        assert_eq!(stem("entities/a.b.md"), "a.b");
    }
}
