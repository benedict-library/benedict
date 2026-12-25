//! The librarian's pick. Agents leave their work in the rooms; the librarian turns what is worth keeping into the
//! filing. Code finds the candidates, a judge command chooses what to file, and an agent command takes the work that
//! needs writing. Every choice is kept in the librarian room, so a saved answer is judged once and a workplace is
//! handed over once for each stretch of notes.
use crate::{promote, records};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

/// Saved answers judged in one cycle, unless LIBRARY_PICK_LIMIT says otherwise.
// 근거: one judgment took 0.45 to 0.71 seconds in a measured run, so twenty keep the step near fifteen seconds.
const JUDGE_LIMIT: usize = 20;
/// Workplaces handed to an agent in one cycle, unless LIBRARY_AGENT_LIMIT says otherwise.
// 근거: one agent task took about two minutes in a measured run; one a cycle keeps a cycle within minutes.
const AGENT_LIMIT: usize = 1;
/// What the judge weighs, unless the operator gives LIBRARY_PICK_BASIS.
const BASIS: &str = "The filing keeps what another agent will reuse: a finished answer to a real question, resting on \
the sources it names. Progress notes, drafts and answers without sources stay in the rooms.";
/// What the agent is asked to do with a quiet workplace.
const HOW: &str = "Read the workplace with `benedict work show ID`, then keep one finished answer with \
`benedict save --refs 'work/ID, the documents it rests on' QUESTION ANSWER`. The librarian judges it and files it.";

/// One pick for library `key`. A workplace is quiet when no note came during the last `interval`; a command gets
/// that long to answer unless LIBRARY_PICK_SECONDS is set.
pub fn step(config: &Path, key: &str, interval: Duration) -> Result<Value> {
    let cap = cap(interval)?;
    // Outside work goes through the courier when the operator says so: the librarian leaves a request in its room and
    // a host `courier handoff` answers it; the answer is read on a later cycle.
    let courier = setting("LIBRARY_PICK_COURIER")?.is_some_and(|v| v.trim() == "1");
    let mut out = json!({});
    out["judge"] = match setting("LIBRARY_JUDGE_COMMAND")? {
        Some(judge) => judge_saved(config, key, &Ask::Command(&judge, cap))?,
        None if courier => judge_saved(config, key, &Ask::Courier)?,
        None => json!({"waiting": records::unfiled(key)?, "reason": "no LIBRARY_JUDGE_COMMAND"}),
    };
    let since = chrono::Duration::from_std(interval).map_err(|e| e.to_string())?;
    let before = (Utc::now() - since).to_rfc3339_opts(SecondsFormat::Micros, true);
    out["agent"] = match setting("LIBRARY_AGENT_COMMAND")? {
        Some(agent) => hand_over(key, &Ask::Command(&agent, cap), &before)?,
        None if courier => hand_over(key, &Ask::Courier, &before)?,
        None => json!({"reason": "no LIBRARY_AGENT_COMMAND"}),
    };
    Ok(out)
}

/// How long an operator's command gets to answer: LIBRARY_PICK_SECONDS, otherwise the interval between cycles.
pub(crate) fn cap(interval: Duration) -> Result<Duration> {
    match setting("LIBRARY_PICK_SECONDS")? {
        Some(text) => text
            .parse::<f64>()
            .ok()
            .and_then(|s| Duration::try_from_secs_f64(s).ok())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| "LIBRARY_PICK_SECONDS must be a positive number of seconds".into()),
        None => Ok(interval),
    }
}

/// Who answers a question of the librarian: a command run here, or the courier on the host.
pub(crate) enum Ask<'a> {
    Command(&'a str, Duration),
    Courier,
}

/// What became of a question.
pub(crate) enum Answer {
    Ready(Value),
    Waiting,
    Failed(String),
}

impl Ask<'_> {
    /// Asks `title` with `input`. Through the courier the first call leaves a request and later calls read its answer;
    /// a failed answer leaves a new request.
    pub(crate) fn ask(&self, key: &str, title: &str, input: &Value) -> Result<Answer> {
        match self {
            Ask::Command(command, cap) => Ok(match run(command, input, *cap) {
                Ok(value) => Answer::Ready(value),
                Err(error) => Answer::Failed(error),
            }),
            Ask::Courier => {
                let asked = records::recall(key, "question", title)?;
                let latest = asked["records"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| r["room"] == "librarian" && r["source"] == "courier:request")
                    .last()
                    .cloned();
                let Some(request) = latest else {
                    records::store(key, "librarian", title, "", &input.to_string(), "courier:request")?;
                    return Ok(Answer::Waiting);
                };
                match delivered(key, &request)? {
                    None => Ok(Answer::Waiting),
                    Some(Ok(value)) => Ok(Answer::Ready(value)),
                    Some(Err(error)) => {
                        records::store(key, "librarian", title, "", &input.to_string(), "courier:request")?;
                        Ok(Answer::Failed(error))
                    }
                }
            }
        }
    }
}

/// The courier's answer to a request, if one came: the host command's last output line as JSON, or why it failed.
fn delivered(key: &str, request: &Value) -> Result<Option<std::result::Result<Value, String>>> {
    let id = &request["id"];
    let source = format!("courier:result/{id}");
    let replies = records::recall(key, "query", &format!("courier/request/{id}"))?;
    let Some(reply) = replies["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["room"] == "librarian" && r["source"] == source)
        .last()
    else {
        return Ok(None);
    };
    let text = reply["answer"].as_str().unwrap_or_default();
    let mut lines = text.lines();
    let ok = lines.next().is_some_and(|head| head.trim() == "External work exit 0");
    if !ok {
        return Ok(Some(Err(text.lines().next().unwrap_or("no answer").to_owned())));
    }
    // The courier ends its preview with its own status line ("[courier] exit 0 · …"); the answer is the line before.
    Ok(Some(
        text.lines()
            .rev()
            .find(|l| !l.trim().is_empty() && !l.starts_with("[courier]"))
            .ok_or_else(|| "the host command printed nothing".to_owned())
            .and_then(|l| serde_json::from_str(l).map_err(|e| format!("the host command's last line is not JSON: {e}"))),
    ))
}

/// Each saved answer not yet filed or judged goes to the judge; what it chooses to file is filed.
fn judge_saved(config: &Path, key: &str, judge: &Ask<'_>) -> Result<Value> {
    let basis = setting("LIBRARY_PICK_BASIS")?.unwrap_or_else(|| BASIS.into());
    let (mut filed, mut kept, mut failed, mut waiting) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for row in records::unjudged(key, limit("LIBRARY_PICK_LIMIT", JUDGE_LIMIT)?)? {
        let id = row["id"].to_string();
        let input = json!({
            "question": "Should this saved answer go into the filing?",
            "options": {"file": "File it: another agent will reuse it", "keep": "Keep it in the room only"},
            "basis": basis,
            "reference": {"id": row["id"], "agent": row["agent"], "at": row["at"], "question": row["question"],
                          "answer": row["answer"], "source": row["source"]},
        });
        let verdict = match judge.ask(key, &format!("judge record {id}"), &input)? {
            Answer::Ready(verdict) => verdict,
            Answer::Waiting => {
                waiting.push(row["id"].clone());
                continue;
            }
            Answer::Failed(error) => {
                fail(key, &id, &error)?;
                failed.push(json!({"id": row["id"], "error": error}));
                continue;
            }
        };
        let choice = verdict["choice"].as_str().unwrap_or_default().to_owned();
        let page = match choice.as_str() {
            "file" => promote::run(config, Some(key), &["--id".into(), id.clone()]),
            "keep" => Ok(Value::Null),
            _ => Err(format!("the judge chose {choice:?}; expected file or keep")),
        };
        match page {
            Ok(page) => {
                let decision = json!({"choice": choice, "verdict": verdict, "filed": page});
                records::store(key, "librarian", &format!("record {id}"), "librarian/pick", &decision.to_string(),
                    &format!("room record {id}"))?;
                if choice == "file" { filed.push(row["id"].clone()) } else { kept.push(row["id"].clone()) }
            }
            Err(error) => {
                fail(key, &id, &error)?;
                failed.push(json!({"id": row["id"], "error": error}));
            }
        }
    }
    let given_up: Vec<Value> = records::given_up(key)?.into_iter().map(|r| r["id"].clone()).collect();
    Ok(json!({"filed": filed, "kept": kept, "waiting": waiting, "failed": failed, "given_up": given_up}))
}

/// A failed judgement is kept in the librarian room, so the next round tries other answers first and counts the tries.
fn fail(key: &str, id: &str, error: &str) -> Result<()> {
    records::store(key, "librarian", &format!("record {id}"), "librarian/pick-failed", &json!({"error": error}).to_string(),
        &format!("room record {id}"))?;
    Ok(())
}

/// Each quiet workplace goes to the agent command, which picks who writes its finished answer.
fn hand_over(key: &str, agent: &Ask<'_>, before: &str) -> Result<Value> {
    let (mut handed, mut failed, mut waiting) = (Vec::new(), Vec::new(), Vec::new());
    for work in records::quiet_work(key, before, limit("LIBRARY_AGENT_LIMIT", AGENT_LIMIT)?)? {
        let id = work["id"].to_string();
        let notes = records::recall(key, "query", &format!("work/{id}"))?;
        let notes: Vec<Value> = notes["records"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|n| json!({"at": n["at"], "agent": n["agent"], "note": n["answer"], "source": n["source"]}))
            .collect();
        let input = json!({
            "task": "write the finished answer of a workplace",
            "library": key, "work_id": work["id"], "question": work["question"], "opened": work["answer"],
            "notes": notes, "how": HOW.replace("ID", &id),
        });
        match agent.ask(key, &format!("write work {id}"), &input)? {
            Answer::Waiting => waiting.push(work["id"].clone()),
            Answer::Ready(reply) => {
                records::store(key, "librarian", &format!("work {id}"), "librarian/agent",
                    &json!({"reply": reply}).to_string(), &format!("work/{id}"))?;
                handed.push(work["id"].clone());
            }
            Answer::Failed(error) => failed.push(json!({"work_id": work["id"], "error": error})),
        }
    }
    Ok(json!({"handed": handed, "waiting": waiting, "failed": failed}))
}

/// Runs an operator's command with `input` as JSON on standard input and reads its last output line as JSON.
pub(crate) fn run(command: &str, input: &Value, cap: Duration) -> Result<Value> {
    let mut child = Command::new("sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("start the command: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("open the command's input")?;
    let text = input.to_string();
    let writer = std::thread::spawn(move || stdin.write_all(text.as_bytes()));
    let mut stdout = child.stdout.take().ok_or("open the command's output")?;
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        stdout.read_to_string(&mut out).map(|_| out)
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if started.elapsed() >= cap {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("no answer within {} seconds", cap.as_secs_f64()));
        }
        // 근거: a judgment takes about half a second, so a look every 50 ms adds at most a tenth to it.
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = writer.join();
    let out = reader.join().map_err(|_| "read the command's output")?.map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("the command ended with {status}"));
    }
    let last = out.lines().rev().find(|l| !l.trim().is_empty()).ok_or("the command printed nothing")?;
    serde_json::from_str(last).map_err(|e| format!("the command's last line is not JSON: {e}"))
}

pub(crate) fn setting(name: &str) -> Result<Option<String>> {
    match std::env::var(name) {
        Ok(value) if value.trim().is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

pub(crate) fn limit(name: &str, default: usize) -> Result<usize> {
    match setting(name)? {
        None => Ok(default),
        Some(text) => text.trim().parse().ok().filter(|n| *n > 0).ok_or_else(|| format!("{name} must be a positive whole number")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_answers_with_its_last_json_line_and_slow_or_broken_ones_fail() {
        let input = json!({"question": "q"});
        let ok = run("cat >/dev/null; echo note; echo '{\"choice\":\"keep\",\"p\":0.8}'", &input, Duration::from_secs(10)).unwrap();
        assert_eq!(ok["choice"], "keep");
        let echoed = run("cat", &input, Duration::from_secs(10)).unwrap();
        assert_eq!(echoed, input);
        assert!(run("sleep 5", &input, Duration::from_millis(200)).is_err());
        assert!(run("cat >/dev/null; echo not json", &input, Duration::from_secs(10)).is_err());
        assert!(run("cat >/dev/null; exit 3", &input, Duration::from_secs(10)).is_err());
    }
}
