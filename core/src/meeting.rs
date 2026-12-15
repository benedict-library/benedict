//! Tasks and mailboxes of the meeting room. Material is put into a named task once under a key and any agent takes it
//! out by task and key, so a request names the task instead of carrying the material. A mailbox keeps every reply put
//! under a topic. Both are room records: `과제 TASK.KEY` (search terms `과제 TASK`) and `회신함 TOPIC` (search terms
//! `회신함`), the names earlier records already have, so what was kept before reads the same.
use crate::records;
use serde_json::{Value, json};
use std::io::Read;

const ROOM: &str = "meeting";

fn task_question(task: &str, key: &str) -> String {
    format!("과제 {task}.{key}")
}

fn mail_question(topic: &str) -> String {
    format!("회신함 {topic}")
}

fn text_mode(args: &mut Vec<String>) -> bool {
    let json = take_flag(args, "--json");
    let text = take_flag(args, "--text");
    text || (!json && std::env::var("LIBRARY_TEXT").is_ok_and(|v| v == "1"))
}

fn take_flag(args: &mut Vec<String>, name: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != name);
    args.len() != before
}

fn stdin_text() -> Result<String, String> {
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

/// Material and replies are kept whole; only the room's own request limit bounds them.
fn keep(library: &str, question: &str, query: &str, answer: &str, source: &str) -> Result<i64, String> {
    let kept = records::store(library, ROOM, question, query, answer, source)?;
    kept["id"].as_i64().ok_or_else(|| format!("the room kept no record: {kept}"))
}

fn rows(library: &str, field: &str, lookup: &str) -> Result<Vec<Value>, String> {
    let found = records::recall(library, field, lookup)?;
    let mut rows: Vec<Value> = found["records"].as_array().cloned().unwrap_or_default().into_iter().filter(|r| r["room"] == ROOM).collect();
    rows.sort_by_key(|r| r["id"].as_i64().unwrap_or(0));
    Ok(rows)
}

/// The material a task record holds: the `text` of its JSON, or the answer itself.
fn material(row: &Value) -> String {
    let answer = row["answer"].as_str().unwrap_or("");
    serde_json::from_str::<Value>(answer).ok().and_then(|v| v["text"].as_str().map(String::from)).unwrap_or_else(|| answer.to_owned())
}

fn with_newline(mut s: String) -> String {
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// Who put a reply: --from, LIBRARY_MAIL_FROM, LIBRARY_AGENT, else the machine's name.
fn sender(from: Option<String>) -> String {
    from.or_else(|| std::env::var("LIBRARY_MAIL_FROM").ok())
        .or_else(|| std::env::var("LIBRARY_AGENT").ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_owned()).unwrap_or_default())
}

pub fn task(args: &[String]) -> Result<(), String> {
    let mut args = args.to_vec();
    let library = crate::option(&mut args, "--library")?.unwrap_or_else(records::default_library);
    let key = crate::option(&mut args, "--key")?;
    let summary = crate::option(&mut args, "--summary")?.unwrap_or_default();
    let span = crate::option(&mut args, "--lines")?;
    let piped = crate::option(&mut args, "--stdin")?;
    let as_text = text_mode(&mut args);
    let usage = "use task open NAME (a meeting room numbered MN for one work, used as TASK), task add TASK (PATH | --stdin PATH) [--key KEY] [--summary TEXT], task list TASK, task get TASK KEY [--lines A-B] or task put TASK SLOT (value on standard input), each with optional --library KEY";
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        // A meeting room for one work: 'M' and the number of the record that opened it, used as the task from then on,
        // so sessions and agents name the room by its number the way they name a reading room.
        ["open", name] => {
            let name = name.trim();
            if name.is_empty() {
                return Err("a meeting room needs the name of its work".into());
            }
            let id = keep(&library, &format!("회의실 열기 {name}"), "회의실 열기", name, &sender(None))?;
            let room = format!("M{id}");
            let body = json!({"path": "", "summary": name, "text": name}).to_string();
            keep(&library, &task_question(&room, "name"), &format!("과제 {room}"), &body, &sender(None))?;
            if as_text {
                crate::out::line(format!("회의실 {room} — {name}"));
            } else {
                crate::out::line(json!({"room": room, "name": name}));
            }
        }
        ["add", task, rest @ ..] => {
            let (path, text) = match (rest, piped) {
                ([], Some(path)) => (path.clone(), stdin_text()?),
                ([path], None) => (path.to_string(), std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("cannot read {path}: {e}"))?),
                _ => return Err(usage.into()),
            };
            let key = key.unwrap_or_else(|| std::path::Path::new(&path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
            if key.is_empty() {
                return Err("a task key is needed (--key)".into());
            }
            let body = json!({"path": path, "summary": summary, "text": text}).to_string();
            let id = keep(&library, &task_question(task, &key), &format!("과제 {task}"), &body, &sender(None))?;
            crate::out::line(json!({"task": task, "key": key, "record": id}));
        }
        ["put", task, slot] => {
            let value = stdin_text()?;
            if value.trim().is_empty() {
                return Err("an empty value is not put".into());
            }
            let id = keep(&library, &task_question(task, slot), &format!("과제 {task}"), &value, &sender(None))?;
            crate::out::line(json!({"task": task, "key": slot, "record": id}));
        }
        ["list", task] => {
            let prefix = format!("과제 {task}.");
            let mut keys: Vec<(String, String)> = Vec::new();
            for row in rows(&library, "query", &format!("과제 {task}"))? {
                let Some(k) = row["question"].as_str().and_then(|q| q.strip_prefix(&prefix)) else { continue };
                let answer = row["answer"].as_str().unwrap_or("");
                let summary = serde_json::from_str::<Value>(answer)
                    .ok()
                    .and_then(|v| v["summary"].as_str().map(String::from))
                    .unwrap_or_else(|| answer.chars().take(80).collect());
                match keys.iter_mut().find(|(x, _)| x == k) {
                    Some(e) => e.1 = summary,
                    None => keys.push((k.to_owned(), summary)),
                }
            }
            if as_text {
                let lines: Vec<String> = keys.iter().map(|(k, s)| format!("{k} — {s}")).collect();
                crate::out::line(if lines.is_empty() { "(과제에 재료 없음)".to_owned() } else { lines.join("\n") });
            } else {
                crate::out::line(json!({"task": task, "keys": keys.iter().map(|(k, s)| json!({"key": k, "summary": s})).collect::<Vec<_>>()}));
            }
        }
        ["get", task, key] => {
            let row = rows(&library, "question", &task_question(task, key))?.pop().ok_or_else(|| format!("task {task} has no key {key}"))?;
            let text = material(&row);
            let shown = match span.as_deref() {
                Some(s) => {
                    let lines: Vec<&str> = text.lines().collect();
                    let (a, b) = s.split_once('-').unwrap_or((s, s));
                    let a: usize = a.parse::<usize>().map_err(|_| "--lines takes A-B")?.max(1);
                    let b: usize = b.parse::<usize>().map_err(|_| "--lines takes A-B")?.min(lines.len());
                    lines.get(a - 1..b).map(|x| x.join("\n")).unwrap_or_default()
                }
                None => text,
            };
            crate::out::print(&with_newline(shown));
        }
        _ => return Err(usage.into()),
    }
    Ok(())
}

pub fn mail(args: &[String]) -> Result<(), String> {
    let mut args = args.to_vec();
    let library = crate::option(&mut args, "--library")?.unwrap_or_else(records::default_library);
    let from = crate::option(&mut args, "--from")?;
    let as_text = text_mode(&mut args);
    let usage = "use mail put TOPIC [--from WHO] (reply on standard input), mail get TOPIC or mail list, each with optional --library KEY";
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["put", topic] => {
            let body = stdin_text()?;
            if body.trim().is_empty() {
                return Err("an empty reply is not put".into());
            }
            let id = keep(&library, &mail_question(topic), "회신함", &body, &sender(from))?;
            crate::out::line(json!({"topic": topic, "record": id}));
        }
        ["get", topic] => {
            let replies: Vec<Value> = rows(&library, "question", &mail_question(topic))?
                .iter()
                .map(|r| json!({"at": r["at"], "from": r["source"], "answer": r["answer"], "record": r["id"]}))
                .collect();
            if as_text {
                let mut out = String::new();
                for (i, r) in replies.iter().enumerate() {
                    let at: String = r["at"].as_str().unwrap_or("").chars().take(19).collect();
                    out.push_str(&format!("[{}] {at} {}\n{}\n", i + 1, r["from"].as_str().unwrap_or(""), r["answer"].as_str().unwrap_or("")));
                }
                out.push_str(&format!("-- {} 건", replies.len()));
                crate::out::line(out);
            } else {
                crate::out::line(json!({"topic": topic, "replies": replies}));
            }
        }
        ["list"] => {
            let mut topics: Vec<(String, i64, String)> = Vec::new();
            for r in rows(&library, "query", "회신함")? {
                let Some(t) = r["question"].as_str().and_then(|q| q.strip_prefix("회신함 ")) else { continue };
                let at = r["at"].as_str().unwrap_or("").to_owned();
                match topics.iter_mut().find(|(x, _, _)| x == t) {
                    Some(e) => {
                        e.1 += 1;
                        e.2 = e.2.clone().max(at);
                    }
                    None => topics.push((t.to_owned(), 1, at)),
                }
            }
            if as_text {
                let lines: Vec<String> = topics.iter().map(|(t, n, at)| format!("{t} : {n} 건 (마지막 {})", at.chars().take(19).collect::<String>())).collect();
                crate::out::line(if lines.is_empty() { "회신함 비어 있음".to_owned() } else { lines.join("\n") });
            } else {
                crate::out::line(json!({"topics": topics.iter().map(|(t, n, at)| json!({"topic": t, "count": n, "last": at})).collect::<Vec<_>>()}));
            }
        }
        _ => return Err(usage.into()),
    }
    Ok(())
}
