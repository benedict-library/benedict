//! Standard output that a reader may close early (`| head`, a missing command in a pipe).
use std::fmt::Display;
use std::io::{self, Write};

/// Writes `text` to standard output. A reader that left early is not an error: the rest is dropped.
pub fn print(text: &str) {
    let mut out = io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush())
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        eprintln!("{}", serde_json::json!({"error": format!("standard output: {e}")}));
    }
}

/// Writes `value` and a line end, like `println!`, under the same rule.
pub fn line(value: impl Display) {
    print(&format!("{value}\n"));
}
