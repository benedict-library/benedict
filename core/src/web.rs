//! `benedict web KEY QUESTION` — search the web for one question, keep the originals on the library's shelf and file
//! the answer in its cabinet. `benedict search --web` runs it through LIBRARY_WEB_CMD on the machine that holds the
//! shelf. Only the question leaves the library, and it is refused first if it looks like a secret, an inside address
//! or a pasted document.
//!
//! The library is a row of the native registry. Its originals go to <wiki_root>/.web-shelf, the same shelf
//! `web-source` uses, so they stay inside its information boundary; the answer becomes its filing page.
//! Settings (environment, else LIBRARY_SEARCH_ENV or ~/.config/library/search.env):
//!   LIBRARY_WEB_SEARCH_CMD      the search means; the question is appended. It prints JSON
//!                               {"summary": text, "sources": [{"url": ..., "note": ...}]}
//!   LIBRARY_WEB_SEARCH_TIMEOUT  whole seconds for the means
//!
//! On the shelf, .web-shelf/<yymmdd>/<sha256>.<ext> holds each response body as received and, for HTML, a .txt with its
//! text alone. .web-shelf/<yymmdd>.jsonl gets one line per search. Nothing on the shelf is replaced. The same question
//! on the same day returns the first result without searching again.
//!
//! Exit: 0 filed; 2 refused, nothing left the library; 3 the means failed; 4 the cabinet refused the answer.
use crate::{catalog, files, local, web_fetch};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

const MAX_SOURCES: usize = 8;
/// The means: a search agent reading several pages took up to about 5 minutes in 2026 deployments; the old
/// reader used the same default. A deployment changes it with LIBRARY_WEB_SEARCH_TIMEOUT.
const MEANS_WAIT: u64 = 360;

/// One setting: the environment first, then the search settings file.
fn setting(name: &str) -> Option<String> {
    if let Some(v) = std::env::var(name).ok().filter(|v| !v.trim().is_empty()) {
        return Some(v);
    }
    let file = std::env::var_os("LIBRARY_SEARCH_ENV")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/library/search.env")))?;
    let text = fs::read_to_string(file).ok()?;
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == name)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Run a deployment's command line (`crate::command_line`) with `args` appended. -> (exit code, stdout, stderr);
/// 124 at the limit.
fn run_cmd(cmd: &str, args: &[&str], wait: u64) -> Result<(i32, String, String)> {
    let (mut command, program) = crate::command_line(cmd)?;
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| crate::start_error(&program, "web search means", e))?;
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        let _ = out_tx.send(s);
    });
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut err, &mut s);
        let _ = err_tx.send(s);
    });
    let deadline = Instant::now() + Duration::from_secs(wait);
    let code = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status.code().unwrap_or(1);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break 124;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // A program the stop did not reach (a script's own child) may keep the pipes open: wait for them briefly.
    let take = |rx: std::sync::mpsc::Receiver<String>| {
        if code == 124 { rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default() } else { rx.recv().unwrap_or_default() }
    };
    let (out, err) = (take(out_rx), take(err_rx));
    let err = if code == 124 { format!("timeout {wait}s {err}") } else { err };
    Ok((code, out, err))
}

fn cut(s: &str) -> String {
    s.trim().chars().take(200).collect()
}

/// -> Ok({"summary", "sources"}) or Err(why). Only the question goes to the means.
fn ask_means(cmd: &str, wait: u64, question: &str) -> Result<Value> {
    let (rc, out, err) = run_cmd(cmd, &[question], wait)?;
    if rc != 0 {
        return Err(format!("rc={rc} {}", cut(if err.trim().is_empty() { &out } else { &err })));
    }
    let found: Value = serde_json::from_str(&out).map_err(|_| format!("형식 어긋남: {}", cut(&out)))?;
    let summary = found["summary"].as_str().map(str::trim).unwrap_or("");
    let mut seen = HashSet::new();
    let mut picked = Vec::new();
    for s in found["sources"].as_array().into_iter().flatten() {
        let url = s["url"].as_str().unwrap_or("");
        if (url.starts_with("http://") || url.starts_with("https://")) && seen.insert(url.to_string()) {
            picked.push(json!({"url": url, "note": s["note"].as_str().unwrap_or("")}));
        }
    }
    if summary.is_empty() || picked.is_empty() {
        return Err(format!("요약이나 출처 URL 없음: {}", cut(&out)));
    }
    picked.truncate(MAX_SOURCES);
    Ok(json!({"summary": summary, "sources": picked}))
}

fn source_line(r: &Value) -> String {
    let (url, note) = (r["url"].as_str().unwrap_or(""), r["note"].as_str().unwrap_or(""));
    let Some(sha) = r["sha256"].as_str() else {
        return format!("- {url} {note} — 원문 못 받음: {}", r["error"].as_str().unwrap_or(""));
    };
    let thin = if r["thin"] == true { " (글자 적음 — 스크립트·차단 화면일 수 있음)" } else { "" };
    let read = r["text_path"].as_str().or(r["path"].as_str()).unwrap_or("");
    format!("- {url} {note} — 서가 {read} sha256 {} {} 수집{thin}", &sha[..12], r["fetched_at"].as_str().unwrap_or(""))
}

/// The cabinet answer: the means' summary first (the page's lead line), then what it is and where each original is.
fn compose(summary: &str, sources: &[Value], day: &str, record_file: &Path) -> String {
    let mut lines = vec![
        summary.to_string(),
        String::new(),
        format!("웹 검색 {day} 바깥 자료 — 위 요약은 검색 수단의 말이고 원문과 대조하기 전이다. 근거로 쓰려면 아래 서가 원문을 읽는다."),
        String::new(),
        "출처:".into(),
    ];
    lines.extend(sources.iter().map(source_line));
    lines.push(String::new());
    lines.push(format!("서가 기록: {}", record_file.display()));
    lines.join("\n")
}

fn report(rec: &Value, record_file: &Path) {
    let sources = rec["sources"].as_array().cloned().unwrap_or_default();
    let got = sources.iter().filter(|r| r.get("sha256").is_some()).count();
    println!("요약: {}", rec["summary"].as_str().unwrap_or(""));
    for r in &sources {
        println!("{}", source_line(r));
    }
    println!("원문 {got}/{}건 받음", sources.len());
    println!("서가 기록: {}", record_file.display());
    println!("서류철: {}", rec["page"].as_str().unwrap_or("None"));
}

/// The writer's page: the legacy '저장: <path>' line, or a JSON line {"saved": true, "path": ...}.
fn saved_path(msg: &str) -> Option<String> {
    if let Some(rest) = msg.split("저장: ").nth(1) {
        return rest.split_whitespace().next().map(str::to_string);
    }
    msg.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|d| d["saved"] == true && d["path"].is_string())
        .and_then(|d| d["path"].as_str().map(str::to_string))
}

/// -> (rc, message). The library's filing page; the row's save_block (if any) refuses first.
fn file_answer(config: &Path, key: &str, row: &Map<String, Value>, question: &str, answer: &str) -> (i32, String) {
    let hits: Vec<String> = row
        .get("save_block")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, p)| {
            p.as_str()
                .and_then(|p| regex::Regex::new(&format!("(?i){p}")).ok())
                .is_some_and(|re| re.is_match(&format!("{question}\n{answer}\n")))
        })
        .map(|(n, _)| n.clone())
        .collect();
    if !hits.is_empty() {
        return (2, format!("거부: {key} 도서관 저장 차단 규칙 — 감지: {}", hits.join("|")));
    }
    match catalog::file_page(config, Some(key), question, answer, "") {
        Ok(v) => (0, v.to_string()),
        Err(e) => (2, format!("거부: {e}")),
    }
}

/// Today's successful search for this exact question, if any.
fn earlier(record_file: &Path, question: &str) -> Option<Value> {
    let text = fs::read_to_string(record_file).ok()?;
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|r| r["question"] == question && r["sources"].as_array().is_some_and(|s| !s.is_empty()))
        .last()
}

fn append(record_file: &Path, rec: &Value) -> Result<()> {
    if let Some(dir) = record_file.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut f = fs::OpenOptions::new().create(true).append(true).open(record_file).map_err(|e| e.to_string())?;
    writeln!(f, "{rec}").map_err(|e| e.to_string())
}

/// The search's clock. Debug builds (the test binaries) honour BENEDICT_TEST_NOW (local time, YYYY-MM-DDTHH:MM:SS) so
/// a test can name the day; release builds never compile that branch.
fn now() -> chrono::NaiveDateTime {
    #[cfg(debug_assertions)]
    if let Some(t) = std::env::var("BENEDICT_TEST_NOW")
        .ok()
        .and_then(|v| chrono::NaiveDateTime::parse_from_str(&v, "%Y-%m-%dT%H:%M:%S").ok())
    {
        return t;
    }
    chrono::Local::now().naive_local()
}

/// The web search. Prints what it did; the value is the exit code.
pub fn run(config: &Path, args: &[String]) -> Result<i32> {
    let [key, question] = args else {
        return Err("web needs a library key and a question".into());
    };
    let question = question.trim();
    let (key, root) = local::selection(config, Some(key))?;
    let registry = local::Registry::open(config)?;
    let row = registry
        .rows
        .get(key.as_str())
        .and_then(Value::as_object)
        .ok_or_else(|| format!("unknown library: {key}"))?;
    let shelf = root.join(".web-shelf");
    files::no_link(&shelf)?;
    if let Some(why) = web_fetch::outbound_block(question, row)? {
        println!("웹 검색 안 함: 바깥으로 보내지 않음({why}) — 공개된 말로 질문을 다시 쓴다");
        return Ok(2);
    }
    let Some(cmd) = setting("LIBRARY_WEB_SEARCH_CMD") else {
        println!("웹 검색 안 함: 이 기기에 LIBRARY_WEB_SEARCH_CMD 설정이 없다");
        return Ok(2);
    };
    let wait = match setting("LIBRARY_WEB_SEARCH_TIMEOUT") {
        Some(s) => s.parse::<u64>().map_err(|_| "LIBRARY_WEB_SEARCH_TIMEOUT must be whole seconds".to_string())?,
        None => MEANS_WAIT,
    };
    let start = now();
    let day = start.format("%y%m%d").to_string();
    let record_file = shelf.join(format!("{day}.jsonl"));
    if let Some(prior) = earlier(&record_file, question) {
        println!("오늘 이미 찾음({}) — 다시 나가지 않았다", prior["at"].as_str().unwrap_or(""));
        report(&prior, &record_file);
        return Ok(0);
    }
    let at = start.format("%Y-%m-%dT%H:%M:%S").to_string();
    let found = match ask_means(&cmd, wait, question) {
        Ok(found) => found,
        Err(why) => {
            append(&record_file, &json!({"question": question, "at": at, "error": why}))?;
            println!("웹 검색 수단 실패: {why}");
            return Ok(3);
        }
    };
    let folder = shelf.join(&day);
    let guard = web_fetch::guard();
    let sources: Vec<Value> = std::thread::scope(|s| {
        let jobs: Vec<_> = found["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|src| {
                let (folder, guard) = (&folder, &guard);
                s.spawn(move || {
                    let fetched = now().format("%Y-%m-%dT%H:%M:%S").to_string();
                    web_fetch::shelve(src["url"].as_str().unwrap(), src["note"].as_str().unwrap_or(""), folder, &**guard, &fetched)
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| json!({"error": "fetch panicked"}))).collect()
    });
    let summary = found["summary"].as_str().unwrap_or("");
    let (rc, msg) = file_answer(config, &key, row, question, &compose(summary, &sources, &day, &record_file));
    let saved = saved_path(&msg);
    let rec = json!({"question": question, "at": at, "summary": summary, "page": saved, "sources": sources});
    append(&record_file, &rec)?;
    report(&rec, &record_file);
    if rc != 0 || saved.is_none() {
        println!("서류철 저장 안 됨: {msg}");
        return Ok(4);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_messages_name_the_page() {
        assert_eq!(saved_path("저장: /w/queries/a.md").as_deref(), Some("/w/queries/a.md"));
        assert_eq!(saved_path("x\n{\"saved\":true,\"path\":\"queries/b.md\"}").as_deref(), Some("queries/b.md"));
        assert_eq!(saved_path("거부: 규칙"), None);
    }
}
