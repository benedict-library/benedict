//! Vectors another system already computed are kept instead of being computed again: `import vectors`
//! takes one line per document and keeps a vector only when its hash is the current file's.
mod common;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output, Stdio},
};

/// A stand-in embedding server that counts the texts it is asked to embed.
fn embedder(asked: std::sync::Arc<std::sync::Mutex<Vec<String>>>) -> String {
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
            let data: Vec<Value> = request["input"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, text)| {
                    let text = text.as_str().unwrap().to_lowercase();
                    asked.lock().unwrap().push(text.clone());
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

struct Library {
    dir: tempfile::TempDir,
}

impl Library {
    fn new() -> Self {
        let library = Library { dir: tempfile::tempdir().unwrap() };
        let wiki = library.path().join("wiki");
        fs::create_dir_all(&wiki).unwrap();
        fs::write(wiki.join("stripes.md"), "# Stripes\n\nA horse with black and white stripes.\n").unwrap();
        fs::write(wiki.join("refunds.md"), "# Refunds\n\nRefunds take five days.\n").unwrap();
        fs::write(wiki.join("shipping.md"), "# Shipping\n\nShipping takes two days.\n").unwrap();
        fs::write(
            library.path().join("library.json"),
            json!({"version":1,"libraries":{"main":{"wiki_root":"wiki","central":true}}}).to_string(),
        )
        .unwrap();
        library
    }
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn cmd(&self, url: Option<&str>) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.current_dir(self.path())
            .env("LIBRARY_PROJECT", "imported")
            .env("LIBRARY_ROOM_SOCKET", common::socket(self.path()))
            .env("LIBRARY_EMBED_MODEL", "fake-1")
            .env_remove("LIBRARY_DB")
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_DB_URL_FILE")
            .env_remove("LIBRARY_CONFIG");
        match url {
            Some(url) => cmd.env("LIBRARY_EMBED_URL", url),
            None => cmd.env_remove("LIBRARY_EMBED_URL"),
        };
        cmd
    }
    fn run(&self, url: Option<&str>, args: &[&str]) -> Output {
        self.cmd(url).args(args).output().unwrap()
    }
    fn sha256(&self, page: &str) -> String {
        format!("{:x}", Sha256::digest(fs::read(self.path().join("wiki").join(page)).unwrap()))
    }
    /// The file another system would export: one document a line.
    fn export(&self) -> String {
        [
            json!({"path":"stripes.md","hash":self.sha256("stripes.md"),"vector":[2.0, 0.0, 0.2]}),
            json!({"path":"refunds.md","hash":"0".repeat(64),"vector":[0.0, 1.0, 0.1]}),
            json!({"path":"gone.md","hash":"1".repeat(64),"vector":[0.0, 1.0, 0.1]}),
        ]
        .iter()
        .map(|row| row.to_string() + "\n")
        .collect()
    }
}

fn json_of(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn a_vector_is_kept_when_its_hash_is_the_current_file_and_the_librarian_embeds_only_the_rest() {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let url = embedder(asked.clone());
    let library = Library::new();
    assert!(library.run(None, &["index"]).status.success());
    fs::write(library.path().join("vectors.jsonl"), library.export()).unwrap();
    let out = library.run(Some(&url), &["import", "vectors", "--model", "fake-1", "vectors.jsonl"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report = json_of(&out);
    assert_eq!(report["imported"], 1, "{report}");
    assert_eq!(report["skipped"]["changed"], 1, "{report}");
    assert_eq!(report["skipped"]["not_indexed"], 1, "{report}");
    assert_eq!(report["dim"], 3, "{report}");
    assert!(asked.lock().unwrap().is_empty(), "importing asks the embedding server nothing");

    // The same file again changes nothing.
    let again = json_of(&library.run(Some(&url), &["import", "vectors", "--model", "fake-1", "vectors.jsonl"]));
    assert_eq!(again["imported"], 0, "{again}");
    assert_eq!(again["skipped"]["already"], 1, "{again}");

    // The imported vector answers a question that shares no word with the page.
    {
        let _room = common::Room::start(|| library.cmd(Some(&url)));
        let result = json_of(&library.run(Some(&url), &["search", "zebra"]));
        assert_eq!(result["engine"], "hybrid-rrf", "{result}");
        assert_eq!(result["hits"][0]["path"], "stripes.md", "{result}");
    }

    // The librarian embeds the two pages without a vector and leaves the imported one alone.
    asked.lock().unwrap().clear();
    let out = library.cmd(Some(&url)).args(["librarian", "--iterations", "1", "--interval", "1"]).output().unwrap();
    let rows = String::from_utf8(out.stdout).unwrap();
    let row: Value = serde_json::from_str(rows.lines().last().unwrap()).unwrap();
    assert_eq!(row["steps"]["vectors"]["documents"], 2, "{row}");
    assert!(asked.lock().unwrap().iter().all(|text| !text.contains("stripes")), "the imported page was embedded again");
}

#[test]
fn vectors_from_another_model_are_refused_and_nothing_is_kept() {
    let library = Library::new();
    assert!(library.run(None, &["index"]).status.success());
    fs::write(library.path().join("vectors.jsonl"), library.export()).unwrap();
    let out = library.run(None, &["import", "vectors", "--model", "other-model", "vectors.jsonl"]);
    assert_eq!(out.status.code(), Some(2));
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("other-model") && error.contains("fake-1") && error.contains("--embed-model"), "{error}");
    let again = json_of(&library.run(None, &["import", "vectors", "--model", "fake-1", "vectors.jsonl"]));
    assert_eq!(again["imported"], 1, "nothing was kept by the refused run: {again}");
}

#[test]
fn the_file_can_come_on_standard_input_and_vectors_of_another_length_stop_the_import() {
    let library = Library::new();
    assert!(library.run(None, &["index"]).status.success());
    let mut child = library
        .cmd(None)
        .args(["import", "vectors", "--model", "fake-1", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(library.export().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(json_of(&out)["imported"], 1);

    let longer = json!({"path":"shipping.md","hash":library.sha256("shipping.md"),"vector":[0.0, 1.0, 0.1, 0.5]}).to_string();
    fs::write(library.path().join("longer.jsonl"), longer).unwrap();
    let out = library.run(None, &["import", "vectors", "--model", "fake-1", "longer.jsonl"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("3"), "{}", String::from_utf8_lossy(&out.stderr));
}
