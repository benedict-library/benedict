//! How long to wait for work that shows no sign of life while it goes on: the step beside a search and a web original.
//! Another program that can be asked is waited for while it is alive (`alive`), and a command that ends by itself until it
//! ends. No number of seconds stands in the code: a wait is thirty times the slowest of its kind seen here, since the same
//! work done together with others has been seen to take twenty times as long. Work never seen before is waited for until
//! it ends, and a wait that was cut lengthens the next one.

use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

type Result<T> = std::result::Result<T, String>;

/// How many times the slowest seen so far a wait is.
const ROOM: u32 = 30;
/// Records kept for each kind of wait.
const KEPT: usize = 50;

/// Beside library.json; a program that knows no library has nowhere to keep records and leaves no file.
fn file() -> Option<PathBuf> {
    let known = std::env::var_os("LIBRARY_CONFIG").is_some() || crate::rooms::socket_path().is_some();
    known.then(|| crate::rooms::data_dir().join("waits.jsonl"))
}

/// (kind, seconds, cut) in the order written; a line that does not read is left out.
fn all() -> Vec<(String, f64, bool)> {
    let text = file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    let read = |line: &str| {
        let v: Value = serde_json::from_str(line).ok()?;
        Some((v["kind"].as_str()?.to_owned(), v["seconds"].as_f64()?, v["cut"].as_bool()?))
    };
    text.lines().filter_map(read).collect()
}

fn records(kind: &str) -> Vec<(f64, bool)> {
    let mut found: Vec<_> = all().into_iter().filter(|(k, ..)| k == kind).map(|(_, s, cut)| (s, cut)).collect();
    found.split_off(found.len().saturating_sub(KEPT))
}

/// The wait for work of this kind, or none while no work of it has ended yet.
pub(crate) fn plan(kind: &str) -> Option<Duration> {
    from(&records(kind))
}

fn from(records: &[(f64, bool)]) -> Option<Duration> {
    let slowest = |of: bool| records.iter().filter(|(_, cut)| *cut == of).map(|(s, _)| *s).fold(0.0, f64::max);
    let ended = slowest(false);
    Duration::try_from_secs_f64(ended * f64::from(ROOM) + slowest(true)).ok().filter(|_| ended > 0.0)
}

/// The wait an operator set in the environment, in whole seconds.
pub(crate) fn set(setting: &str) -> Result<Option<Duration>> {
    match std::env::var(setting) {
        Ok(s) => s.trim().parse().map(|s| Some(Duration::from_secs(s))).map_err(|_| format!("{setting} must be whole seconds")),
        Err(_) => Ok(None),
    }
}

/// Keeps how long one piece of work took, or the wait it was cut at. A folder that cannot be written keeps nothing.
pub(crate) fn keep(kind: &str, took: Duration, cut: bool) {
    use std::io::Write;
    // Work that ended within the clock's step still took some time.
    let line = json!({"kind": kind, "seconds": took.as_secs_f64().max(0.001), "cut": cut});
    let Some(file) = file() else { return };
    let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(&file) else { return };
    let _ = out.write_all(format!("{line}\n").as_bytes());
    let every = all();
    // Once a kind holds twice what is read of it, the lines no wait reads any more go.
    if every.iter().filter(|(k, ..)| k == kind).count() >= 2 * KEPT {
        let mut left = std::collections::HashMap::new();
        let mut kept: Vec<String> = Vec::new();
        for (k, seconds, cut) in every.iter().rev() {
            let n = left.entry(k.as_str()).or_insert(0);
            *n += 1;
            if *n <= KEPT {
                kept.push(json!({"kind": k, "seconds": seconds, "cut": cut}).to_string() + "\n");
            }
        }
        kept.reverse();
        let _ = crate::files::atomic(&file, kept.concat().as_bytes(), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_leaves_room_for_work_done_together_with_other_work() {
        assert_eq!(from(&[]), None, "work never seen before is waited for until it ends");
        assert_eq!(from(&[(4.0, true)]), None, "a cut says only that it takes longer");
        assert_eq!(from(&[(1.0, false), (2.0, false)]), Some(Duration::from_secs(60)), "thirty times the slowest");
        assert_eq!(from(&[(2.0, false), (60.0, true)]), Some(Duration::from_secs(120)), "a cut lengthens the next wait");
    }
}
