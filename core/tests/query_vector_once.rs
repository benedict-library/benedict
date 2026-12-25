//! A central search makes the question's vector once and hands it to every library it reads: libraries
//! that share an embedding server and each embed the same question again wait for one another.
mod common;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
    sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}},
};

const QUERY: &str = "task: search result | query: ";

/// A stand-in embedding server that counts the questions it embeds: texts about animals point one way, every other
/// text another.
fn embedder(questions: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            let texts = request["input"].as_array().unwrap();
            if texts.iter().any(|t| t.as_str().unwrap().starts_with(QUERY)) {
                questions.fetch_add(1, Ordering::SeqCst);
            }
            let data: Vec<Value> = texts
                .iter()
                .enumerate()
                .map(|(i, text)| {
                    let text = text.as_str().unwrap().to_lowercase();
                    let animal = ["zebra", "horse", "stripes"].iter().any(|w| text.contains(w));
                    json!({"index": i, "embedding": if animal { [1.0, 0.0, 0.1] } else { [0.0, 1.0, 0.1] }})
                })
                .collect();
            let reply = json!({"data": data}).to_string();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len());
        }
    });
    url
}

/// A stand-in gate: answers each request with one hit and keeps what it was asked.
fn gate() -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            kept.lock().unwrap().push(serde_json::from_str::<Value>(&line).unwrap());
            writeln!(&stream, "{}", json!({"hits":[{"path":"entities/ferry.md"}]})).unwrap();
        }
    });
    (address, asked)
}

fn cmd(base: &Path, url: &str, model: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(base)
        .env("LIBRARY_PROJECT", "vector-once")
        .env("LIBRARY_ROOM_SOCKET", common::socket(base))
        .env("LIBRARY_EMBED_URL", url)
        .env("LIBRARY_EMBED_MODEL", model)
        .env_remove("LIBRARY_DB")
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_CONFIG");
    cmd
}

/// A library with vectors: the librarian embeds its pages once through the stand-in.
fn library(base: &Path, url: &str) {
    let wiki = base.join("wiki");
    fs::create_dir_all(&wiki).unwrap();
    fs::write(wiki.join("stripes.md"), "# Stripes\n\nA horse with black and white stripes.\n").unwrap();
    fs::write(wiki.join("refunds.md"), "# Refunds\n\nRefunds take five days.\n").unwrap();
    fs::write(
        base.join("library.json"),
        json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
    )
    .unwrap();
    let out = cmd(base, url, "fake-1").args(["librarian", "--iterations", "1", "--interval", "1"]).output().unwrap();
    let rows = String::from_utf8_lossy(&out.stdout);
    let row: Value = serde_json::from_str(rows.lines().last().unwrap_or("{}")).unwrap();
    assert_eq!(row["steps"]["vectors"]["status"], "ok", "{row}");
}

fn json_of(out: &Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The question's vector as the gate carries it: the model's name, a colon, and the little-endian bytes in hex.
fn carried(model: &str, vector: &[f32]) -> String {
    let hex: String = vector.iter().flat_map(|x| x.to_le_bytes()).map(|b| format!("{b:02x}")).collect();
    format!("{model}:{hex}")
}

fn unit(v: [f32; 3]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter().map(|x| x / n).collect()
}

#[test]
fn a_central_search_embeds_the_question_once_and_hands_its_vector_to_the_libraries_it_reads() {
    let questions = Arc::new(AtomicUsize::new(0));
    let url = embedder(Arc::clone(&questions));
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    library(base, &url);
    let (harbor, harbor_asked) = gate();
    let (bay, bay_asked) = gate();
    let path = base.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    reg["libraries"]["harbor"] = json!({"name":"Harbor library","gate":harbor,"token":"t"});
    reg["libraries"]["bay"] = json!({"name":"Bay library","gate":bay,"token":"t"});
    reg["libraries"]["main"]["reads"] = json!(["harbor", "bay"]);
    fs::write(&path, reg.to_string()).unwrap();
    let _room = common::Room::start(|| cmd(base, &url, "fake-1"));
    questions.store(0, Ordering::SeqCst);
    let found = json_of(&cmd(base, &url, "fake-1").args(["search", "zebra"]).output().unwrap());
    assert_eq!(found["semantic"]["status"], "ok", "{found}");
    assert_eq!(found["hits"][0]["path"], "stripes.md", "{found}");
    assert_eq!(questions.load(Ordering::SeqCst), 1, "the question is embedded once");
    let expected = carried("fake-1", &unit([1.0, 0.0, 0.1]));
    for asked in [harbor_asked, bay_asked] {
        let args = asked.lock().unwrap()[0]["args"].clone();
        let args: Vec<&str> = args.as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
        let at = args.iter().position(|a| *a == "--vector").unwrap_or_else(|| panic!("no --vector in {args:?}"));
        assert_eq!(args[at + 1], expected);
        assert_eq!(args.last(), Some(&"zebra"));
    }
}

/// A gate of an older Benedict, which knows no --vector, refuses it: a newer gate in its own words, an older one passes
/// the option on and the command refuses it.
fn old_gate(refusal: &'static str) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let refused = request["args"].as_array().unwrap().iter().any(|a| a == "--vector");
            kept.lock().unwrap().push(request);
            let reply = if refused {
                json!({"error": refusal})
            } else {
                json!({"hits":[{"path":"entities/tide.md"}]})
            };
            writeln!(&stream, "{reply}").unwrap();
        }
    });
    (address, asked)
}

#[test]
fn a_gate_that_knows_no_vector_is_asked_again_without_it() {
    let questions = Arc::new(AtomicUsize::new(0));
    let url = embedder(Arc::clone(&questions));
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    library(base, &url);
    for refusal in ["option --vector is not available here", "unrecognized option: --vector"] {
    let (old, asked) = old_gate(refusal);
    let path = base.join("library.json");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    reg["libraries"]["bay"] = json!({"name":"Bay library","gate":old,"token":"t"});
    reg["libraries"]["main"]["reads"] = json!(["bay"]);
    fs::write(&path, reg.to_string()).unwrap();
    let _room = common::Room::start(|| cmd(base, &url, "fake-1"));
    let found = json_of(&cmd(base, &url, "fake-1").args(["search", "zebra"]).output().unwrap());
    assert_eq!(found["near"][0]["hits"][0]["path"], "entities/tide.md", "{found}");
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2, "asked with the vector, then without it");
    assert_eq!(asked[1]["args"], json!(["--top", "3", "zebra"]));
    }
}

#[test]
fn a_search_given_the_question_vector_does_not_embed_the_question_again() {
    let questions = Arc::new(AtomicUsize::new(0));
    let url = embedder(Arc::clone(&questions));
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    library(base, &url);
    let _room = common::Room::start(|| cmd(base, &url, "fake-1"));
    questions.store(0, Ordering::SeqCst);
    // The vector says animals while the words say nothing: the given vector is what ranks.
    let vector = carried("fake-1", &unit([1.0, 0.0, 0.1]));
    let found = json_of(&cmd(base, &url, "fake-1").args(["search", "--vector", &vector, "black white"]).output().unwrap());
    assert_eq!(found["semantic"]["status"], "ok", "{found}");
    assert_eq!(found["hits"][0]["path"], "stripes.md", "{found}");
    assert_eq!(questions.load(Ordering::SeqCst), 0, "a given vector is used as it is");
}

#[test]
fn a_vector_from_another_model_is_not_used() {
    let questions = Arc::new(AtomicUsize::new(0));
    let url = embedder(Arc::clone(&questions));
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    library(base, &url);
    let _room = common::Room::start(|| cmd(base, &url, "fake-1"));
    questions.store(0, Ordering::SeqCst);
    let vector = carried("other-model", &unit([0.0, 1.0, 0.1]));
    let found = json_of(&cmd(base, &url, "fake-1").args(["search", "--vector", &vector, "zebra"]).output().unwrap());
    assert_eq!(found["semantic"]["status"], "ok", "{found}");
    assert_eq!(found["hits"][0]["path"], "stripes.md", "{found}");
    assert_eq!(questions.load(Ordering::SeqCst), 1, "the library embeds the question with its own model");
}
