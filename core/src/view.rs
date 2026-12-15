//! The lines of a page a reader asked for: a range, the lines that hold a word, or the contents by heading. A long
//! page is then read in the parts the work needs, by the line numbers a search or the contents gave.
use regex::Regex;
use std::sync::LazyLock;

/// What `read` shows of a text: lines A-B (--lines), the lines holding one of the words (--q), or the contents (--toc).
#[derive(Default)]
pub(crate) struct View<'a> {
    pub lines: Option<(usize, usize)>,
    pub words: Option<&'a str>,
    pub toc: bool,
}

/// --lines A-B or --lines A, counted from 1.
pub(crate) fn span(text: &str) -> Result<(usize, usize), String> {
    let (first, last) = text.split_once('-').unwrap_or((text, text));
    let number = |part: &str| part.trim().parse::<usize>().ok().filter(|n| *n >= 1);
    match (number(first), number(last)) {
        (Some(a), Some(b)) if a <= b => Ok((a, b)),
        _ => Err("--lines takes A-B or A, line numbers counted from 1".into()),
    }
}

/// A heading of Markdown ("## Beds") or of a converted document ("Ⅱ. 기술성", "3.1 시장", "제2장 총칙").
fn is_heading(line: &str) -> bool {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(#{1,6}\s+\S|[ⅠⅡⅢⅣⅤⅥⅦⅧⅨⅩ]+\.\s*\S|\d{1,2}(\.\d{1,2})*\.?\s+\S|제\s*\d+\s*[장절]\s)").unwrap()
    });
    HEADING.is_match(line)
}

impl View<'_> {
    pub(crate) fn any(&self) -> bool {
        self.lines.is_some() || self.words.is_some() || self.toc
    }

    /// The chosen lines, each with its number; the contents give where each heading starts, how many lines and
    /// characters stand under it and how many of the lines are table rows.
    pub(crate) fn show(&self, text: &str, korean: bool) -> String {
        let lines: Vec<&str> = text.lines().collect();
        let count = lines.len();
        let mut shown = String::new();
        if self.toc {
            let mut starts: Vec<usize> = (0..count).filter(|&i| is_heading(lines[i])).collect();
            if starts.first() != Some(&0) && count > 0 {
                starts.insert(0, 0);
            }
            for (at, &start) in starts.iter().enumerate() {
                let end = starts.get(at + 1).copied().unwrap_or(count);
                let part = &lines[start..end];
                let title: String = match (is_heading(lines[start]), korean) {
                    (true, _) => lines[start].trim().chars().take(60).collect(),
                    (false, true) => "(머리)".into(),
                    (false, false) => "(before the first heading)".into(),
                };
                let chars: usize = part.iter().map(|line| line.chars().count()).sum();
                let tables = part.iter().filter(|line| line.trim_start().starts_with('|')).count();
                shown += &if korean {
                    format!("{}: {title} — {}줄 · {chars}자 · 표 줄 {tables}\n", start + 1, end - start)
                } else {
                    format!("{}: {title} — {} lines · {chars} chars · {tables} table lines\n", start + 1, end - start)
                };
            }
            return shown;
        }
        let numbers: Vec<usize> = match (self.lines, self.words) {
            (Some((first, last)), _) => (first..=last.min(count)).collect(),
            (None, Some(words)) => {
                let words: Vec<&str> = words.split_whitespace().collect();
                let mut near: Vec<usize> = (1..=count)
                    .filter(|&i| words.iter().any(|word| lines[i - 1].contains(word)))
                    .flat_map(|i| [i - 1, i, i + 1])
                    .filter(|&i| i >= 1 && i <= count)
                    .collect();
                near.sort_unstable();
                near.dedup();
                if near.is_empty() {
                    return if korean { "(이 낱말이 든 줄 없음)\n" } else { "(no line holds these words)\n" }.into();
                }
                near
            }
            (None, None) => (1..=count).collect(),
        };
        for i in numbers {
            shown += &format!("{i}: {}\n", lines[i - 1]);
        }
        shown
    }
}
