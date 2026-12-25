//! What an agent's program runs around a request (a Claude Code or Codex hook). It reads the hook's JSON on standard
//! input and prints what the library already holds for the request, so an earlier decision reaches the agent before
//! the agent has thought of searching. A hook must not stop the agent: every outcome ends with 0, and a library that
//! cannot be searched is named in the text, so silence never reads as "nothing is there".
use crate::{bundle, local, records, redact, vectors};
use serde_json::{Value, json};
use std::{io::Read, path::Path};

/// Pages shown, as many as a central search shows of each library it reads.
const PAGES: usize = 3;
/// Pages whose lines compete: an answer often stands in a page ranked below the first three. A page below them is shown
/// when it holds one of the lines.
const BROUGHT: usize = 20;
/// Saved answers shown, as many as a search lists.
const ANSWERS: usize = 3;
/// A saved question is shown up to the length a search shows of its answer.
const QUESTION_CHARS: usize = 300;

pub fn run() -> i32 {
    let mut input = String::new();
    let told = std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| e.to_string())
        .and_then(|_| serde_json::from_str::<Value>(&input).map_err(|e| format!("the hook's input: {e}")))
        .and_then(|event| context(&event).map(|text| text.map(|t| (event["hook_event_name"].clone(), t))));
    match told {
        Ok(Some((event, text))) => crate::out::line(json!({
            "hookSpecificOutput": {"hookEventName": event, "additionalContext": text}
        })),
        Ok(None) => {}
        Err(e) => eprintln!("{}", json!({"error": e})),
    }
    0
}

fn context(event: &Value) -> Result<Option<String>, String> {
    // A resumed conversation replays what it was told at its start.
    let start = match event["source"].as_str() {
        Some(source @ ("startup" | "clear" | "compact")) if event["hook_event_name"] == "SessionStart" => Some(source),
        _ => None,
    };
    let request = match event["hook_event_name"].as_str() {
        Some("UserPromptSubmit") => event["prompt"].as_str().unwrap_or(""),
        _ => "",
    };
    if start.is_none() && local::words(request).next().is_none() {
        return Ok(None);
    }
    let config = std::env::var("LIBRARY_CONFIG").map_err(|_| "no library on this machine: LIBRARY_CONFIG is not set")?;
    let registry = local::Registry::open(Path::new(&config))?;
    let key = registry.key(None)?;
    let name = registry.rows[key]["name"].as_str().unwrap_or(key);
    let ko = local::korean();
    if let Some(source) = start {
        let ends = match (source == "compact", ko) {
            (true, true) => format!("이 대화는 압축됐다. 앞선 결정과 이유는 {name}에 남아 있다.\n{}", commands(ko)),
            (true, false) => {
                format!("This conversation was compacted. Earlier decisions and their reasons are kept in {name}.\n{}", commands(ko))
            }
            _ => commands(ko).to_owned(),
        };
        let held = bundle::text(&registry, key, bundle::LIMIT - ends.chars().count() - 1, ko);
        return Ok(match held {
            Ok(Some(held)) => Some(format!("{held}\n{ends}")),
            // An empty library, or one that cannot be read now: after a compaction the line still says where to look.
            _ if source == "compact" => Some(ends),
            Ok(None) => None,
            Err(e) => return Err(e),
        });
    }
    Ok(Some(match earlier(&registry, key, request) {
        Ok(found) => answer(name, &found, ko),
        Err(e) if ko => format!("{name}: 이번에는 찾지 못했다({e}).\n방은 benedict room serve로 켠다."),
        Err(e) => format!("{name} was not searched: {e}\nbenedict room serve starts its room."),
    }))
}

/// The library's pages and saved answers for this request. It is the hook's look, not the agent's, so no record is
/// kept and `activity` goes on counting what agents did. A long request is searched by its first part, the length of
/// text that gets one vector.
fn earlier(registry: &local::Registry, key: &str, request: &str) -> Result<Value, String> {
    let query: String = request.chars().take(vectors::PART).collect();
    let mut found = local::search_in(registry, key, &query, BROUGHT, local::near_wait()?, false, None)?;
    if records::enabled() {
        // One more than is shown tells whether others were left out.
        found["asked"] = Value::Array(records::asked(key, request, &query, ANSWERS + 1)?);
    }
    redact::value(&mut found);
    Ok(found)
}

fn answer(name: &str, found: &Value, ko: bool) -> String {
    let rows = |key: &str| found[key].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let (asked, hits) = (rows("asked"), rows("hits"));
    let mut lines = vec![if ko {
        format!("{name}에서 이 요청으로 찾은 것:")
    } else {
        format!("What {name} holds for this request:")
    }];
    for row in asked.iter().take(ANSWERS) {
        let question: String = row["question"].as_str().unwrap_or("").chars().take(QUESTION_CHARS).collect();
        lines.push(match (row["same"] == true, ko) {
            (true, true) => format!("- 같은 질문의 앞선 답: {question}"),
            (true, false) => format!("- Answered before, the same question: {question}"),
            (false, true) => format!("- 낱말이 겹치는 앞선 답: {question}"),
            (false, false) => format!("- Answered before, sharing words: {question}"),
        });
        lines.push(format!("  {}", row["answer"].as_str().unwrap_or("")));
        if let Some(source) = row["source"].as_str().filter(|s| !s.is_empty()) {
            lines.push(format!("  {}: {source}", if ko { "출처" } else { "Sources" }));
        }
    }
    if asked.len() > ANSWERS {
        lines.push(if ko { "- 앞선 답이 더 있다." } else { "- More saved answers share words with it." }.into());
    }
    let mut inside: Vec<&Value> = rows("lines").iter().collect();
    for (at, hit) in hits.iter().enumerate() {
        // The sentences of the page nearest the request; a passage's stand under its original's path.
        let page = hit["original"].as_str().or_else(|| hit["path"].as_str());
        if at >= PAGES && !inside.iter().any(|row| row["path"].as_str() == page) {
            continue;
        }
        lines.push(format!("- {}", local::hit_line(hit)));
        inside.retain(|row| {
            let here = row["path"].as_str() == page;
            if here {
                lines.push(format!("  {}: {}", row["line"], row["text"].as_str().unwrap_or("")));
            }
            !here
        });
    }
    if asked.is_empty() && hits.is_empty() {
        lines.push(if ko { "- 없음" } else { "- nothing" }.into());
    }
    lines.push(commands(ko).into());
    lines.join("\n")
}

fn commands(ko: bool) -> &'static str {
    if ko {
        "원문은 benedict read 경로, 다른 낱말로 찾기는 benedict search \"낱말\", 관련 글 백 개까지의 속을 한 번에 찾기는 benedict find \"낱말|낱말\" --in \"질문\", 결정 남기기는 benedict save로 한다."
    } else {
        "benedict read PATH opens an original, benedict search \"WORDS\" searches with other words, benedict find \"WORD|WORD\" --in \"QUESTION\" looks inside up to a hundred related documents at once, and benedict save keeps a decision for the next session."
    }
}
