//! A long shelf original is also indexed passage by passage, so a question finds the place inside it.
//! `LIBRARY_SHELF_PASSAGES` is a pattern of the shelf paths to split (none by default). A passage is the
//! document `shelf:<path>#L<first>-<last>`; reading it returns those lines of the original.

use regex::Regex;
use std::collections::{BTreeSet, HashMap};

/// A passage closes at the first line end after this many characters, or before a heading.
const SIZE: usize = 400;

/// The pattern of the shelf paths whose originals are split, when one is set.
pub(crate) fn pattern() -> Result<Option<Regex>, String> {
    match std::env::var("LIBRARY_SHELF_PASSAGES") {
        Ok(p) if !p.trim().is_empty() => Regex::new(&p).map(Some).map_err(|e| format!("LIBRARY_SHELF_PASSAGES: {e}")),
        _ => Ok(None),
    }
}

/// The first and last line (from 1) of each passage; empty when the text is one passage.
pub(crate) fn split(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut first, mut last, mut size, mut any) = (1, 0, 0, false);
    for (i, line) in text.lines().enumerate() {
        if line.starts_with('#') && any {
            out.push((first, i));
            (first, size, any) = (i + 1, 0, false);
        }
        last = i + 1;
        size += line.chars().count();
        any |= !line.trim().is_empty();
        if size >= SIZE {
            if any {
                out.push((first, last));
            }
            (first, size, any) = (last + 1, 0, false);
        }
    }
    if any {
        out.push((first, last));
    }
    if out.len() < 2 {
        out.clear();
    }
    out
}

/// The path of the passage of `path` that holds these lines.
pub(crate) fn key(path: &str, first: usize, last: usize) -> String {
    format!("{path}#L{first}-{last}")
}

/// The original's path and the lines a passage path names.
pub(crate) fn parse(path: &str) -> Option<(&str, usize, usize)> {
    let (original, lines) = path.rsplit_once("#L")?;
    let (first, last) = lines.split_once('-')?;
    let (first, last): (usize, usize) = (first.parse().ok()?, last.parse().ok()?);
    (first >= 1 && first <= last).then_some((original, first, last))
}

/// A passage's text: a heading that names the original and the lines, then the lines.
pub(crate) fn text(original: &str, full: &str, first: usize, last: usize) -> String {
    let original = original.strip_prefix("shelf:").unwrap_or(original);
    let name = original.rsplit('/').next().unwrap_or(original);
    let body: Vec<&str> = full.lines().skip(first - 1).take(last + 1 - first).collect();
    format!("# {name} {first}-{last}\n\n{}\n", body.join("\n"))
}

/// What a line is matched by: the two-syllable pieces of each Hangul run, and each other run of two letters or
/// digits or more whole, in lower case. A Korean word carries endings, so pieces match where whole words do not.
fn grams(text: &str) -> Vec<String> {
    fn close(run: &mut Vec<char>, hangul: bool, out: &mut Vec<String>) {
        if hangul {
            out.extend(run.windows(2).map(|pair| pair.iter().collect::<String>()));
        } else if run.len() >= 2 {
            out.push(run.iter().collect());
        }
        run.clear();
    }
    let (mut out, mut run, mut hangul) = (Vec::new(), Vec::new(), false);
    for c in text.chars() {
        let now = crate::local::hangul(c);
        if !run.is_empty() && (now != hangul || !(now || c.is_alphanumeric())) {
            close(&mut run, hangul, &mut out);
        }
        if now || c.is_alphanumeric() {
            hangul = now;
            run.extend(c.to_lowercase());
        }
    }
    close(&mut run, hangul, &mut out);
    out
}

/// The lines of these documents nearest the question in words, best first: (document, line from 1). An agent that
/// has the documents a search found still has to find the place inside them; this finds it across all of them.
pub(crate) fn lines(question: &str, docs: &[&str], top: usize) -> Vec<(usize, usize)> {
    let asked: BTreeSet<String> = grams(question).into_iter().collect();
    let mut rows: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for (doc, text) in docs.iter().enumerate() {
        for (i, line) in text.lines().enumerate() {
            let parts = grams(line);
            if parts.iter().any(|p| asked.contains(p)) {
                rows.push((doc, i + 1, parts));
            } else if !parts.is_empty() {
                rows.push((doc, i + 1, vec![String::new(); parts.len()]));
            }
        }
    }
    if rows.is_empty() {
        return Vec::new();
    }
    let all = rows.len() as f64;
    let mean = rows.iter().map(|r| r.2.len()).sum::<usize>() as f64 / all;
    let mut holds: HashMap<&str, f64> = HashMap::new();
    for (_, _, parts) in &rows {
        for part in parts.iter().map(String::as_str).filter(|p| asked.contains(*p)).collect::<BTreeSet<_>>() {
            *holds.entry(part).or_default() += 1.0;
        }
    }
    let mut scored: Vec<(f64, usize, usize)> = Vec::new();
    for (doc, line, parts) in &rows {
        let mut score = 0.0;
        for term in &asked {
            let count = parts.iter().filter(|p| *p == term).count() as f64;
            if count > 0.0 {
                let held = holds[term.as_str()];
                score += (1.0 + (all - held + 0.5) / (held + 0.5)).ln() * count * 2.2
                    / (count + 1.2 * (0.25 + 0.75 * parts.len() as f64 / mean));
            }
        }
        if score > 0.0 {
            scored.push((score, *doc, *line));
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    scored.into_iter().take(top).map(|(_, doc, line)| (doc, line)).collect()
}

/// The written lines (from 1) inside part `best` of `text`, where a part is `part` characters: the same split
/// the librarian embeds, so the part nearest the question in meaning can be shown as lines. At most `top`.
pub(crate) fn part_lines(text: &str, part: usize, best: usize, top: usize) -> Vec<usize> {
    let (start, end) = (best * part, (best + 1) * part);
    let mut at = 0;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let first = at;
        let last = first + line.chars().count();
        at = last + 1;
        if first >= end || out.len() == top {
            break;
        }
        if last > start && !line.trim().is_empty() {
            out.push(i + 1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_that_shares_the_questions_words_comes_first_across_documents() {
        let talk = "인사
층을 쌓는 규칙이 정해지면 필요한 층까지 계산할 수 있습니다
끝";
        let other = "날씨가 좋다
계산기는 책상 위에 있다";
        assert_eq!(lines("층이 무한이면 계산할 수 있나", &[other, talk], 2)[0], (1, 2));
        assert!(lines("없는 낱말", &[other, talk], 2).is_empty());
        assert!(lines("계산", &[], 2).is_empty());
    }

    #[test]
    fn the_lines_of_a_part_are_the_written_lines_inside_its_characters() {
        // Parts of 10 characters: "첫 줄 하나"(6)+newline, "둘"(1)+newline, ""(0)+newline, then the second part.
        let text = "첫 줄 하나\n둘\n\n셋째 줄은 길다\n넷\n다섯 여섯 일곱 여덟 아홉";
        assert_eq!(part_lines(text, 10, 0, 9), vec![1, 2]);
        assert_eq!(part_lines(text, 10, 1, 9), vec![4, 5]);
        assert_eq!(part_lines(text, 10, 1, 1), vec![4]);
        assert!(part_lines(text, 10, 9, 9).is_empty());
    }

    #[test]
    fn a_long_original_splits_into_passages_that_cover_every_written_line() {
        let turn = "가".repeat(250);
        let text = format!("# talk\n\n{turn}\n{turn}\n\n## next\n{turn}\nshort\n");
        let parts = split(&text);
        assert_eq!(parts, [(1, 4), (5, 8)]);
        assert!(split("# short\n\none line\n").is_empty());
        assert!(text.lines().enumerate().all(|(i, line)| line.trim().is_empty()
            || parts.iter().any(|&(a, b)| a <= i + 1 && i + 1 <= b)));
    }

    #[test]
    fn a_passage_path_names_its_original_and_lines() {
        let path = key("shelf:research/talk.md", 172, 174);
        assert_eq!(path, "shelf:research/talk.md#L172-174");
        assert_eq!(parse(&path), Some(("shelf:research/talk.md", 172, 174)));
        assert_eq!(parse("shelf:notes#L1-2.md"), None);
        assert_eq!(parse("shelf:plain.md"), None);
        assert_eq!(parse("shelf:x.md#L5-3"), None);
        assert_eq!(text("shelf:a/talk.md", "one\ntwo\nthree\nfour", 2, 3), "# talk.md 2-3\n\ntwo\nthree\n");
    }
}
