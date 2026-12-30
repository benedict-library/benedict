//! No number of seconds in the code stops work. Another program is waited for while it is alive (`src/alive.rs`); a number stands
//! only where nothing is stopped by it or where waiting on is worse, and each of those is named here with its reason.

/// (file, words of the line, why a number may stand there)
const MAY: &[(&str, &str, &str)] = &[
    ("alive.rs", "const BEAT", "how often the other side is asked whether it is alive"),
    ("care.rs", "const READY", "the first cycle starts after it with or without the embedding server"),
    ("care.rs", "const AGAIN", "a rest between two tries"),
    ("care.rs", "TcpStream::connect_timeout(address", "asked again every quarter second"),
    ("care.rs", "set_read_timeout(Some(Duration::from_secs(2)))", "asked again every quarter second"),
    ("care.rs", "connect_timeout(&address, Duration::from_secs(1))", "whether a server already listens on this computer"),
    ("embed.rs", "const CONNECT", "whether a server is there, not how long it works"),
    ("local.rs", "const CONNECT", "whether a gate is there, not how long it works"),
    ("web_fetch.rs", "const CONNECT_WAIT", "whether a site is there, not how long it sends"),
    ("rooms.rs", "const HANDSHAKE", "whether the program on the port is this library's room"),
    ("gate.rs", "std::thread::sleep(Duration::from_secs(5))", "a rest between two tries"),
    ("gate.rs", "const NONCE_LIFE", "how long a challenge may be answered: security, not work"),
    ("gate.rs", "set_read_timeout(Some(Duration::from_secs(10)))", "a caller that connects and says nothing"),
    ("index_store.rs", "const WRITE_WAIT", "a PostgreSQL lock this same process may hold"),
    ("librarian.rs", "const CHECK", "how often it looks"),
    ("librarian.rs", "Some(Duration::from_secs(30))", "how often it looks"),
    ("search_room.rs", "const CHANGES_WAIT", "a search then answers from what is loaded; the changes are read on"),
    ("shelf_text.rs", "const RETRY", "when a document is read again"),
    ("sorting.rs", "Duration::from_secs(86400)", "a day's work, asked for by its caller"),
    ("web.rs", "recv_timeout(Duration::from_secs(5))", "what a stopped program left in its pipe"),
];

#[test]
fn a_number_of_seconds_stops_no_work() {
    let number = regex::Regex::new(r#"from_secs(_f64)?\(\s*\d|from_millis\(\s*\d{4,}|from_mins\(\s*\d|_TIMEOUT"\s*,\s*\d"#).unwrap();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if !name.ends_with(".rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.split("#[cfg(test)]\nmod ").next().unwrap().lines().enumerate() {
            let said = line.trim_start().starts_with("//");
            if !said && number.is_match(line) && !MAY.iter().any(|(f, words, _)| *f == name && !words.is_empty() && line.contains(words)) {
                found.push(format!("{name}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "wait while the other side is alive (alive.rs) instead:\n{}", found.join("\n"));
}
