// The central library reads a library that runs in another container through that library's gate
// (`"gate": "HOST:PORT"` in its registry row): a search adds its hits under `near`, and read and search
// with `--library` go to it. The library behind the gate keeps its own container and registry.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_CONFIG")
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn run(data: &Path, args: &[&str]) -> Value {
    let out = cmd(data).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The commands a stand-in gate was asked for. A row without a pass first asks for a challenge; a stand-in gives
/// none, so the command goes as it is.
fn asked_for(asked: &Arc<Mutex<Vec<Value>>>) -> Vec<Value> {
    asked.lock().unwrap().iter().filter(|r| r["cmd"] != "nonce").cloned().collect()
}

/// A stand-in gate: answers each request with `reply` and keeps what it was asked.
fn gate(reply: Value) -> (String, Arc<Mutex<Vec<Value>>>) {
    slow_gate(reply, std::time::Duration::ZERO)
}

/// The same stand-in gate, answering each request after `delay`.
fn slow_gate(reply: Value, delay: std::time::Duration) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            kept.lock().unwrap().push(serde_json::from_str::<Value>(&line).unwrap());
            std::thread::sleep(delay);
            writeln!(&stream, "{reply}").unwrap();
        }
    });
    (address, asked)
}

fn central(data: &Path, address: &str) {
    run(data, &["init"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/refund.md"), "# Refund\n\nRefunds within 14 days.\n").unwrap();
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let key = reg["libraries"].as_object().unwrap().keys().next().unwrap().clone();
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":address});
    reg["libraries"][&key]["reads"] = json!(["harbor"]);
    fs::write(&path, reg.to_string()).unwrap();
    run(data, &["index"]);
}

#[test]
fn a_central_search_adds_the_hits_of_a_library_behind_its_gate() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let remote = json!({"library":"harbor","hits":[{"path":"entities/ferry.md","title":"Ferry","score":0.5}]});
    let (address, asked) = gate(remote);
    central(data, &address);
    let _room = common::Room::start(|| cmd(data));
    let found = run(data, &["search", "refund"]);
    assert_eq!(found["hits"][0]["path"], "entities/refund.md");
    let near = found["near"].as_array().unwrap();
    assert_eq!(near.len(), 1);
    assert_eq!(near[0]["library"], "harbor");
    assert_eq!(near[0]["name"], "Harbor library");
    assert_eq!(near[0]["hits"][0]["path"], "entities/ferry.md");
    assert_eq!(asked_for(&asked)[0], json!({"cmd":"search","args":["--top","3","refund"]}));
}

#[test]
fn read_and_search_with_library_go_to_the_gate() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (address, asked) = gate(json!({"library":"harbor","path":"entities/ferry.md","text":"Ferry at dawn."}));
    central(data, &address);
    let page = run(data, &["read", "--library", "harbor", "entities/ferry.md"]);
    assert_eq!(page["text"], "Ferry at dawn.");
    assert_eq!(asked_for(&asked)[0], json!({"cmd":"read","args":["entities/ferry.md"]}));
    let _room = common::Room::start(|| cmd(data));
    run(data, &["search", "--library", "harbor", "--top", "2", "ferry"]);
    assert_eq!(asked_for(&asked)[1], json!({"cmd":"search","args":["--top","2","ferry"]}));
}

#[test]
fn a_gate_that_does_not_answer_is_reported_beside_the_hits() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    // A gate that takes the connection and closes it without a word: a port only let go could be taken by the
    // stand-in gate of a test running beside this one, which would answer.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || listener.incoming().flatten().for_each(drop));
    central(data, &closed);
    let _room = common::Room::start(|| cmd(data));
    let found = run(data, &["search", "refund"]);
    assert_eq!(found["hits"][0]["path"], "entities/refund.md");
    assert!(found["near"][0]["error"].as_str().unwrap().contains("gate"), "{found}");
}

#[test]
fn a_gate_row_is_refused_as_central_or_with_a_wiki_root() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    central(data, "127.0.0.1:9");
    let path = data.join("library.json");
    let good: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for bad in [json!({"name":"H","gate":"127.0.0.1:9","wiki_root":"h"}), json!({"name":"H","gate":""})] {
        let mut reg = good.clone();
        reg["libraries"]["harbor"] = bad;
        fs::write(&path, reg.to_string()).unwrap();
        let out = cmd(data).args(["read", "--library", "harbor", "entities/x.md"]).output().unwrap();
        assert!(!out.status.success());
    }
}

#[test]
fn libraries_behind_gates_are_asked_together() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    // Each stand-in answers once the other was asked as well. Asked one after the other, the first waits in vain. The
    // time a search takes is not measured: it grows with whatever else the computer does.
    let (asked, alone) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let together = |reply: Value| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (asked, alone) = (Arc::clone(&asked), Arc::clone(&alone));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                BufReader::new(&stream).read_line(&mut String::new()).unwrap();
                asked.fetch_add(1, SeqCst);
                let since = std::time::Instant::now();
                while asked.load(SeqCst) < 2 {
                    // Before the searcher asks whether this gate is alive, which would count as a request.
                    if since.elapsed() > std::time::Duration::from_secs(4) {
                        alone.fetch_add(1, SeqCst);
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                writeln!(&stream, "{reply}").unwrap();
            }
        });
        address
    };
    let first = together(json!({"hits":[{"path":"entities/ferry.md"}]}));
    let second = together(json!({"hits":[{"path":"entities/tide.md"}]}));
    central(data, &first);
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let key = reg["libraries"].as_object().unwrap().iter().find(|(_, r)| r["central"] == true).unwrap().0.clone();
    // With passes each library is asked once, so two requests are the two libraries.
    reg["libraries"]["harbor"]["token"] = json!("t");
    reg["libraries"]["bay"] = json!({"name":"Bay library","gate":second,"token":"t"});
    reg["libraries"][&key]["reads"] = json!(["harbor", "bay"]);
    fs::write(&path, reg.to_string()).unwrap();
    let _room = common::Room::start(|| cmd(data));
    let found = run(data, &["search", "refund"]);
    assert_eq!(alone.load(SeqCst), 0, "one library was asked after the other had answered");
    assert_eq!(found["near"][0]["hits"][0]["path"], "entities/ferry.md");
    assert_eq!(found["near"][1]["hits"][0]["path"], "entities/tide.md");
}

#[test]
fn search_and_read_print_text_for_people_and_agents() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (address, _) = gate(json!({"library":"harbor","hits":[{"path":"entities/ferry.md","excerpt":"---\ntitle: Ferry times\n---\n"}]}));
    central(data, &address);
    fs::write(data.join("wiki/entities/refund.md"), "---\ntitle: Refund rule\n---\nRefunds within 14 days.\n").unwrap();
    run(data, &["index"]);
    let _room = common::Room::start(|| cmd(data));
    let text = |args: &[&str], lang: &str| {
        let out = cmd(data).env("LIBRARY_LANG", lang).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    let ko = text(&["search", "--text", "refund"], "ko");
    let lines: Vec<&str> = ko.lines().collect();
    assert!(lines[0].starts_with("## 검색실 — "), "{ko}");
    assert!(lines.contains(&"entities/refund.md — Refund rule"), "{ko}");
    let at = lines.iter().position(|l| *l == "## 다른 도서관 — Harbor library [harbor] (그 도서관 순위 1건)").expect(&ko);
    assert_eq!(lines[at + 1], "entities/ferry.md — Ferry times");
    let en = text(&["search", "--text", "refund"], "en");
    assert!(en.contains("## Other library — Harbor library [harbor] (its top 1)"), "{en}");
    let page = text(&["read", "--text", "entities/refund.md"], "ko");
    assert!(page.starts_with("## entities/refund.md"), "{page}");
    assert!(page.contains("Refunds within 14 days."), "{page}");
}

#[test]
fn a_central_search_can_ask_for_more_hits_of_each_library_without_the_distance_limit() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let remote = json!({"library":"harbor","hits":[
        {"path":"entities/ferry.md","distance":0.12},
        {"path":"entities/samsung.md","distance":0.41}]});
    let (address, asked) = gate(remote);
    central(data, &address);
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let key = reg["libraries"].as_object().unwrap().iter().find(|(_, r)| r["central"] == true).unwrap().0.clone();
    reg["libraries"][&key]["maxd"] = json!(0.24);
    fs::write(&path, reg.to_string()).unwrap();
    let _room = common::Room::start(|| cmd(data));
    let found = run(data, &["search", "--near", "20", "refund"]);
    // A caller that puts all the libraries in one list ranks the hits itself, so none is left out for its distance.
    assert_eq!(asked_for(&asked)[0]["args"], json!(["--top", "20", "refund"]));
    let hits: Vec<&str> = found["near"][0]["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap()).collect();
    assert_eq!(hits, ["entities/ferry.md", "entities/samsung.md"], "{found}");
    assert!(found["near"][0].get("maxd").is_none(), "{found}");
    // Without the option the search is as it was: three hits of each, within the limit.
    let found = run(data, &["search", "refund"]);
    assert_eq!(asked_for(&asked)[1]["args"], json!(["--top", "3", "refund"]));
    assert_eq!(found["near"][0]["hits"].as_array().unwrap().len(), 1, "{found}");
    let out = cmd(data).args(["search", "--near", "0", "refund"]).output().unwrap();
    assert!(!out.status.success());
}

#[test]
fn a_central_maxd_keeps_only_near_hits_within_that_vector_distance() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let remote = json!({"library":"harbor","hits":[
        {"path":"entities/ferry.md","excerpt":"---\ntitle: Ferry times\n---\n","distance":0.12},
        {"path":"entities/samsung.md","distance":0.41},
        {"path":"entities/party.md","title":"Refund party","distance":0.31},
        {"path":"entities/older.md","excerpt":"A refund rule kept by another library","distance":0.35},
        {"path":"entities/tide.md"}]});
    let (address, _) = gate(remote);
    central(data, &address);
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let key = reg["libraries"].as_object().unwrap().iter().find(|(_, r)| r["central"] == true).unwrap().0.clone();
    reg["libraries"][&key]["maxd"] = json!(0.24);
    fs::write(&path, reg.to_string()).unwrap();
    let _room = common::Room::start(|| cmd(data));
    let found = run(data, &["search", "refund"]);
    let hits: Vec<&str> = found["near"][0]["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap()).collect();
    // A hit farther than maxd is left out; a hit whose library measured no distance cannot be judged and stays, and a
    // hit whose title or excerpt holds every word of the question as written stays whatever its distance.
    assert_eq!(hits, ["entities/ferry.md", "entities/party.md", "entities/older.md", "entities/tide.md"], "{found}");
    assert_eq!(found["near"][0]["maxd"], 0.24);
    let out = cmd(data).env("LIBRARY_LANG", "ko").args(["search", "--text", "refund"]).output().unwrap();
    let ko = String::from_utf8(out.stdout).unwrap();
    assert!(ko.contains("entities/ferry.md — Ferry times [거리 0.12]"), "{ko}");
    assert!(!ko.contains("samsung"), "{ko}");
    // Nothing within the limit: the library says so instead of showing its top hits.
    let (far, _) = gate(json!({"hits":[{"path":"entities/samsung.md","distance":0.41}]}));
    reg["libraries"]["harbor"]["gate"] = json!(far);
    fs::write(&path, reg.to_string()).unwrap();
    let out = cmd(data).env("LIBRARY_LANG", "ko").args(["search", "--text", "refund"]).output().unwrap();
    let ko = String::from_utf8(out.stdout).unwrap();
    assert!(ko.contains("## 다른 도서관 — 가까운 자료 없음 (거리 0.24 안): Harbor library [harbor]"), "{ko}");
}

#[test]
fn maxd_must_be_a_vector_distance() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    central(data, "127.0.0.1:9");
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let key = reg["libraries"].as_object().unwrap().iter().find(|(_, r)| r["central"] == true).unwrap().0.clone();
    reg["libraries"][&key]["maxd"] = json!("near");
    fs::write(&path, reg.to_string()).unwrap();
    let out = cmd(data).args(["read", "entities/refund.md"]).output().unwrap();
    assert!(!out.status.success());
}

#[test]
fn a_gate_that_answers_too_late_says_how_long_it_was_waited_for() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (address, _) = slow_gate(json!({"hits":[]}), std::time::Duration::from_secs(3));
    central(data, &address);
    let _room = common::Room::start(|| cmd(data));
    let out = cmd(data).env("LIBRARY_GATE_TIMEOUT", "1").args(["search", "refund"]).output().unwrap();
    let found: Value = serde_json::from_slice(&out.stdout).unwrap();
    let e = found["near"][0]["error"].as_str().unwrap();
    assert!(e.contains("1 s") && e.contains("LIBRARY_GATE_TIMEOUT"), "{e}");
}

/// A gate as they are: it answers a challenge at once, whatever else it does.
#[test]
fn a_gate_that_is_alive_is_waited_for_however_long_its_answer_takes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let asked = Arc::new(Mutex::new(0));
    let beats = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let beats = Arc::clone(&beats);
            std::thread::spawn(move || {
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                if serde_json::from_str::<Value>(&line).unwrap()["cmd"] == "nonce" {
                    *beats.lock().unwrap() += 1;
                    return writeln!(&stream, "{}", json!({"nonce":"n"})).unwrap();
                }
                std::thread::sleep(std::time::Duration::from_secs(12));
                writeln!(&stream, "{}", json!({"hits":[{"path":"entities/ferry.md","title":"Ferry"}]})).unwrap();
            });
        }
    });
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    central(data, &address);
    let _room = common::Room::start(|| cmd(data));
    let out = cmd(data).args(["search", "refund"]).output().unwrap();
    let found: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(found["near"][0]["hits"][0]["path"], "entities/ferry.md", "{}", found["near"]);
    assert!(*asked.lock().unwrap() >= 2, "it was asked whether it is alive while its answer was awaited");
}

#[test]
fn the_other_library_heading_names_its_key_and_an_unknown_key_lists_the_keys() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (address, _) = gate(json!({"library":"harbor","hits":[{"path":"entities/ferry.md","title":"Ferry"}]}));
    central(data, &address);
    let _room = common::Room::start(|| cmd(data));
    let out = cmd(data).args(["search", "--text", "refund"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Harbor library [harbor]"), "{text}");
    let out = cmd(data).args(["read", "--library", "harbr", "entities/ferry.md"]).output().unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unknown library: harbr") && err.contains("harbor — Harbor library"), "{err}");
}

#[test]
fn libraries_with_nothing_near_share_one_line_and_lines_skip_the_front_matter() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let (first, _) = gate(json!({"hits":[]}));
    let (second, _) = gate(json!({"hits":[]}));
    central(data, &first);
    fs::write(data.join("wiki/entities/ferry.md"), "---\ntitle: Ferry refund\ntags: [ferry, refund]\n---\n\n# Ferry refund\n\nA ferry refund is paid within 7 days.\n").unwrap();
    let path = data.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let key = reg["libraries"].as_object().unwrap().iter().find(|(_, r)| r["central"] == true).unwrap().0.clone();
    reg["libraries"]["bay"] = json!({"name":"Bay library","gate":second});
    reg["libraries"][&key]["reads"] = json!(["harbor", "bay"]);
    fs::write(&path, reg.to_string()).unwrap();
    run(data, &["index"]);
    let _room = common::Room::start(|| cmd(data));
    let out = cmd(data).env("LIBRARY_LANG", "en").args(["search", "--text", "ferry refund"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let near: Vec<&str> = text.lines().filter(|l| l.starts_with("## Other library")).collect();
    assert_eq!(near, ["## Other library — nothing near: Harbor library [harbor], Bay library [bay]"], "{text}");
    // The lines inside the hits come from the body, not from the front matter.
    assert!(!text.contains("entities/ferry.md:2 ") && !text.contains("entities/ferry.md:3 "), "{text}");
    assert!(text.contains("A ferry refund is paid"), "{text}");
}
