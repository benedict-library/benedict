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
/// How many characters of a value without a summary task list shows.
const PREVIEW: usize = 80;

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

/// The keys a handed work uses: the material, the instruction, and the slot the answer goes into.
const MATERIAL: &str = "재료";
const INSTRUCTION: &str = "지시";
const REPLY: &str = "회신";

/// What another agent is handed: the task's name and the commands to read it and to put the answer, nothing more.
fn request(task: &str, material: &str, library: &str) -> String {
    if !crate::local::korean() {
        return format!(
            "The work is in the library's meeting-room task {task}. First read the instruction and the material:\n\
             benedict task get {task} {INSTRUCTION} --library {library}\n\
             benedict task get {task} {material} --library {library}\n\
             When it is done, put the answer here on standard input:\n\
             benedict task put {task} {REPLY} --library {library}\n"
        );
    }
    format!(
        "맡긴 일은 도서관 회의실 과제 {task}에 있습니다. 먼저 이 두 명령으로 지시와 재료를 읽으세요:\n\
         benedict task get {task} {INSTRUCTION} --library {library}\n\
         benedict task get {task} {material} --library {library}\n\
         일을 마치면 답을 표준 입력으로 이 자리에 넣으세요:\n\
         benedict task put {task} {REPLY} --library {library}\n"
    )
}

/// One value put into a task: through the library's gate when it is reached that way, else into this room.
fn add_value(library: &str, task: &str, key: &str, path: &str, summary: &str, text: &str) -> Result<Value, String> {
    if crate::work::behind_gate(library) {
        return crate::work::to_gate(library, "task", vec!["add".into(), task.into(), key.into(), text.into()]);
    }
    let body = json!({"path": path, "summary": summary, "text": text}).to_string();
    let id = keep(library, &task_question(task, key), &format!("과제 {task}"), &body, &sender(None))?;
    Ok(json!({"task": task, "key": key, "record": id}))
}

/// The latest value of a task's key, or None when nothing was put there.
fn value_of(library: &str, task: &str, key: &str) -> Result<Option<String>, String> {
    if crate::work::behind_gate(library) {
        return match crate::work::to_gate(library, "task", vec!["get".into(), task.into(), key.into()]) {
            Ok(reply) => Ok(reply["text"].as_str().map(String::from)),
            Err(e) if e.contains(&format!("task {task} has no key {key}")) => Ok(None),
            Err(e) => Err(e),
        };
    }
    Ok(rows(library, "question", &task_question(task, key))?.pop().map(|r| material(&r)))
}

/// The answer of a handed work: the task's reply slot first; only when it is empty what the worker printed, marked
/// as a fallback so it is counted apart from the work done in the meeting room. What was printed is a file here
/// (`--fallback PATH`) or comes on standard input named like `task add --stdin PATH`, for a caller on another machine.
fn answer(library: &str, task: &str, fallback: Option<&str>, piped: Option<&str>, as_text: bool) -> Result<(), String> {
    if let Some(text) = value_of(library, task, REPLY)?.filter(|t| !t.trim().is_empty()) {
        let text = with_newline(text);
        if as_text {
            crate::out::print(&text);
        } else {
            crate::out::line(json!({"task": task, "slot": REPLY, "from": "room", "answer": text}));
        }
        return Ok(());
    }
    let printed = match (fallback, piped) {
        (Some(path), _) => std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("cannot read {path}: {e}"))?,
        (None, Some(_)) => stdin_text()?,
        (None, None) => String::new(),
    };
    if printed.trim().is_empty() {
        return Err(format!("task {task} has nothing in {REPLY} and no printed answer to fall back on"));
    }
    let from = fallback.or(piped).unwrap_or_default();
    if crate::local::korean() {
        eprintln!("폴백: 회의실 과제 {task}의 {REPLY} 자리가 비어 표준출력({from})을 답으로 받았습니다");
    } else {
        eprintln!("fallback (폴백): the slot {REPLY} of task {task} is empty, so the printed output ({from}) is taken as the answer");
    }
    let text = with_newline(printed);
    if as_text {
        crate::out::print(&text);
    } else {
        crate::out::line(json!({"task": task, "slot": REPLY, "from": "fallback", "answer": text}));
    }
    Ok(())
}

pub fn task(args: &[String]) -> Result<(), String> {
    let mut args = args.to_vec();
    let library = crate::option(&mut args, "--library")?.unwrap_or_else(records::default_library);
    let key = crate::option(&mut args, "--key")?;
    let summary = crate::option(&mut args, "--summary")?.unwrap_or_default();
    let span = crate::option(&mut args, "--lines")?;
    let piped = crate::option(&mut args, "--stdin")?;
    let ask = crate::option(&mut args, "--ask")?;
    let fallback = crate::option(&mut args, "--fallback")?;
    let as_text = text_mode(&mut args);
    let usage = "use task open NAME (a meeting room numbered MN for one work, used as TASK), task add TASK (PATH | --stdin PATH) [--key KEY] [--summary TEXT], task list TASK, task get TASK KEY [--lines A-B], task put TASK SLOT (value on standard input), task hand TASK (PATH | --stdin PATH) --ask TEXT [--key KEY] [--summary TEXT] or task answer TASK [--fallback PATH | --stdin PATH], each with optional --library KEY";
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    // Handing a work over and taking its answer are made of add and get, so they go the same way here or through a gate.
    match words.as_slice() {
        ["hand", task, rest @ ..] => {
            let ask = ask.filter(|a| !a.trim().is_empty()).ok_or("a hand needs the instruction (--ask TEXT)")?;
            let (path, text) = match (rest, piped) {
                ([], Some(path)) => (path, stdin_text()?),
                ([path], None) => (path.to_string(), std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("cannot read {path}: {e}"))?),
                _ => return Err(usage.into()),
            };
            let key = key.unwrap_or_else(|| MATERIAL.to_owned());
            let material = add_value(&library, task, &key, &path, &summary, &text)?;
            let instruction = add_value(&library, task, INSTRUCTION, "", "", &ask)?;
            let request = request(task, &key, &library);
            if as_text {
                crate::out::print(&request);
            } else {
                crate::out::line(json!({"task": task, "request": request, "material": material, "instruction": instruction}));
            }
            return Ok(());
        }
        ["answer", task] => return answer(&library, task, fallback.as_deref(), piped.as_deref(), as_text),
        _ => {}
    }
    // A library reached through its gate keeps its meeting rooms there: a value this side reads (standard input
    // or a file here) goes along as the last word, since the gate takes no standard input of its own.
    if crate::work::behind_gate(&library) {
        let sent: Vec<String> = match words.as_slice() {
            ["open", _] | ["list", _] => words.iter().map(|w| w.to_string()).collect(),
            ["get", task, key] => {
                let mut sent = vec!["get".into(), task.to_string(), key.to_string()];
                if let Some(span) = &span {
                    sent.extend(["--lines".into(), span.clone()]);
                }
                sent
            }
            ["put", task, slot] => vec!["put".into(), task.to_string(), slot.to_string(), stdin_text()?],
            ["add", task, rest @ ..] => {
                let (path, text) = match (rest, &piped) {
                    ([], Some(path)) => (path.clone(), stdin_text()?),
                    ([path], None) => (path.to_string(), std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?),
                    _ => return Err(usage.into()),
                };
                let key = key.clone().unwrap_or_else(|| std::path::Path::new(&path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
                vec!["add".into(), task.to_string(), key, text]
            }
            _ => return Err(usage.into()),
        };
        let reply = crate::work::to_gate(&library, "task", sent)?;
        match reply["text"].as_str() {
            Some(text) => crate::out::print(&with_newline(text.to_owned())),
            None => crate::out::line(reply),
        }
        return Ok(());
    }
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
            // Each key once, the latest put winning: its summary, how many lines it holds, and whether the summary is
            // a cut of the value (then the reader knows to take it out whole with task get).
            let mut keys: Vec<(String, String, usize, bool)> = Vec::new();
            for row in rows(&library, "query", &format!("과제 {task}"))? {
                let Some(k) = row["question"].as_str().and_then(|q| q.strip_prefix(&prefix)) else { continue };
                let answer = row["answer"].as_str().unwrap_or("");
                let text = material(&row);
                let lines = text.lines().count().max(1);
                let given = serde_json::from_str::<Value>(answer).ok().and_then(|v| v["summary"].as_str().map(String::from));
                let (summary, cut) = match given {
                    Some(s) => (s, lines > 1 || text.chars().count() > PREVIEW),
                    None if text.chars().count() > PREVIEW || lines > 1 => {
                        let mut s: String = text.lines().next().unwrap_or("").chars().take(PREVIEW).collect();
                        s.push('…');
                        (s, true)
                    }
                    None => (text.trim_end().to_owned(), false),
                };
                match keys.iter_mut().find(|e| e.0 == k) {
                    Some(e) => *e = (k.to_owned(), summary, lines, cut),
                    None => keys.push((k.to_owned(), summary, lines, cut)),
                }
            }
            if as_text {
                let lines: Vec<String> = keys
                    .iter()
                    .map(|(k, s, n, cut)| match cut {
                        true => format!("{k} — {s} ({n}줄 — 다 읽기: task get {task} {k})"),
                        false => format!("{k} — {s}"),
                    })
                    .collect();
                crate::out::line(if lines.is_empty() { "(과제에 재료 없음)".to_owned() } else { lines.join("\n") });
            } else {
                crate::out::line(json!({"task": task, "keys": keys.iter().map(|(k, s, n, cut)| json!({"key": k, "summary": s, "lines": n, "cut": cut})).collect::<Vec<_>>()}));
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
