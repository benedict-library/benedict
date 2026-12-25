//! A being with a key of its own: an agent that calls a library's gate without a pass makes a key the first time,
//! under its name (LIBRARY_AGENT), and the gate keeps that name with the public key. Each request then answers a
//! challenge the gate gave once (`{"cmd":"nonce"}`) with a signature the kept key checks. Another key under a kept
//! name, a signature by another key and a used challenge are refused.
mod common;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    path::Path,
    process::{Child, Command},
};

fn cmd(data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
    cmd.current_dir(data)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env("LIBRARY_DB", data.join("records.sqlite"))
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_GATE_SIGN_CMD")
        .env_remove("LIBRARY_GATE_VERIFY_CMD")
        .env("LIBRARY_CONFIG", data.join("library.json"))
        .env("LIBRARY_ROOM_SOCKET", common::socket(data));
    cmd
}

fn run(data: &Path, args: &[&str]) -> Value {
    let out = cmd(data).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

struct Gate(Child);
impl Drop for Gate {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn harbor(data: &Path) -> (common::Room, Gate, String) {
    run(data, &["init", "--key", "harbor", "--name", "Harbor library"]);
    fs::create_dir_all(data.join("wiki/entities")).unwrap();
    fs::write(data.join("wiki/entities/ferry.md"), "# Ferry\n\nThe ferry leaves at dawn.\n").unwrap();
    run(data, &["index"]);
    let room = common::Room::start(|| cmd(data));
    let (child, address) = common::open_gate(cmd(data));
    (room, Gate(child), address)
}

fn ask(address: &str, request: Value) -> Value {
    let stream = TcpStream::connect(address).unwrap();
    writeln!(&stream, "{request}").unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

/// A client computer whose registry names only the gate, with no pass.
fn client(dir: &Path, address: &str) -> std::path::PathBuf {
    let client = dir.join("client");
    fs::create_dir_all(&client).unwrap();
    fs::write(
        client.join("library.json"),
        json!({"version":1,"libraries":{"harbor":{"name":"Harbor library","gate":address}}}).to_string(),
    )
    .unwrap();
    client
}

fn agent(client: &Path, name: &str, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_benedict"))
        .current_dir(client)
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_ROOM_HOME")
        .env_remove("LIBRARY_GATE_SIGN_CMD")
        .env("LIBRARY_DB", client.join("c.sqlite3"))
        .env("LIBRARY_CONFIG", client.join("library.json"))
        .env("XDG_CONFIG_HOME", client.join("config"))
        .env("LOCALAPPDATA", client.join("config"))
        .env("LIBRARY_AGENT", name)
        .args(args)
        .output()
        .unwrap()
}

fn key() -> Ed25519KeyPair {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A search signed by `signer` that claims `name` and `public`, answering `nonce`.
fn signed(name: &str, public: &[u8], signer: &Ed25519KeyPair, nonce: &str) -> Value {
    let args = json!(["ferry"]);
    let text = format!("benedict gate\n{nonce}\nsearch\n{args}");
    json!({"cmd":"search","args":args,"signed":{"name":name,"public":hex(public),"nonce":nonce,
        "signature":hex(signer.sign(text.as_bytes()).as_ref())}})
}

fn nonce(address: &str) -> String {
    let v = ask(address, json!({"cmd":"nonce"}));
    v["nonce"].as_str().unwrap_or_else(|| panic!("no nonce: {v}")).to_owned()
}

#[test]
fn two_agents_without_a_pass_get_in_with_a_key_each() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let (_room, _gate, address) = harbor(&data);
    let client = client(temp.path(), &address);
    for name in ["claude", "gemini"] {
        for read in [false, true] {
            let args: &[&str] =
                if read { &["read", "--library", "harbor", "entities/ferry.md"] } else { &["search", "--library", "harbor", "ferry"] };
            let out = agent(&client, name, args);
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                text.contains("ferry") || text.contains("Ferry"),
                "{name} got in without a pass: {text} {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
    let kept = run(&data, &["gate", "keys", "list"]);
    assert_eq!(kept["beings"], json!(["claude", "gemini"]), "{kept}");
    // The key stays on the agent's computer, readable by its owner only.
    let file = client.join("config/benedict/keys/claude.pk8");
    assert!(file.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn another_name_another_key_and_a_used_nonce_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let (_room, _gate, address) = harbor(&data);
    let (ferry, other) = (key(), key());

    let n = nonce(&address);
    let first = ask(&address, signed("ferry", ferry.public_key().as_ref(), &ferry, &n));
    assert_eq!(first["hits"][0]["path"], "entities/ferry.md", "a new name is kept on its first call: {first}");

    let again = ask(&address, signed("ferry", ferry.public_key().as_ref(), &ferry, &n));
    assert!(again["error"].as_str().unwrap_or("").contains("nonce"), "a used nonce: {again}");

    let n = nonce(&address);
    let taken = ask(&address, signed("ferry", other.public_key().as_ref(), &other, &n));
    assert!(taken["error"].as_str().unwrap_or("").contains("another key"), "another key under a kept name: {taken}");

    let n = nonce(&address);
    let forged = ask(&address, signed("ferry", ferry.public_key().as_ref(), &other, &n));
    assert!(forged["error"].as_str().unwrap_or("").contains("signature"), "a signature by another key: {forged}");

    let made_up = ask(&address, signed("ferry", ferry.public_key().as_ref(), &ferry, "00"));
    assert!(made_up["error"].as_str().unwrap_or("").contains("nonce"), "a nonce the gate never gave: {made_up}");

    // A signature holds for the command it was made for only.
    let n = nonce(&address);
    let mut moved = signed("ferry", ferry.public_key().as_ref(), &ferry, &n);
    moved["cmd"] = json!("read");
    moved["args"] = json!(["entities/ferry.md"]);
    let moved = ask(&address, moved);
    assert!(moved["error"].as_str().unwrap_or("").contains("signature"), "a signature moved to another command: {moved}");

    let n = nonce(&address);
    let back = ask(&address, signed("ferry", ferry.public_key().as_ref(), &ferry, &n));
    assert_eq!(back["hits"][0]["path"], "entities/ferry.md", "the kept being comes back: {back}");
}

#[test]
fn the_owner_keeps_a_resident_from_another_computer_by_its_public_key() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let (_room, _gate, address) = harbor(&data);
    let client = client(temp.path(), &address);
    // The agent's computer shows its public key, made on first use; the same key the next time.
    let shown = agent(&client, "skiff", &["gate", "key"]);
    let mine: Value = serde_json::from_slice(&shown.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&shown.stderr)));
    assert_eq!(mine["name"], "skiff");
    let public = mine["public"].as_str().unwrap().to_owned();
    assert_eq!(public.len(), 64);
    let again: Value = serde_json::from_slice(&agent(&client, "skiff", &["gate", "key"]).stdout).unwrap();
    assert_eq!(again["public"], public.as_str());
    // The owner keeps that name with that key; then a request signed by another key under the name is refused.
    assert_eq!(run(&data, &["gate", "keys", "add", "skiff", &public])["kept"], "skiff");
    let other = key();
    let n = nonce(&address);
    let taken = ask(&address, signed("skiff", other.public_key().as_ref(), &other, &n));
    assert!(taken["error"].as_str().unwrap_or("").contains("another key"), "{taken}");
    let found = agent(&client, "skiff", &["search", "--library", "harbor", "ferry"]);
    assert!(String::from_utf8_lossy(&found.stdout).contains("ferry"), "{}", String::from_utf8_lossy(&found.stderr));
    let bad = cmd(&data).args(["gate", "keys", "add", "skiff", "zz"]).output().unwrap();
    assert!(!bad.status.success());
}

#[test]
fn a_kept_being_saves_only_after_the_owner_grants_it() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let (_room, _gate, address) = harbor(&data);
    let client = client(temp.path(), &address);
    let save = ["save", "--library", "harbor", "--query", "ferry", "When does the ferry leave?", "At dawn."];
    let refused = agent(&client, "robin", &save);
    let text = format!("{}{}", String::from_utf8_lossy(&refused.stdout), String::from_utf8_lossy(&refused.stderr));
    assert!(text.contains("may not save"), "a kept being does not save until the owner grants it: {text}");
    assert!(cmd(&data).args(["gate", "keys", "save", "nobody"]).output().unwrap().status.code() != Some(0));
    assert_eq!(run(&data, &["gate", "keys", "save", "robin"])["save"], "robin");
    assert_eq!(run(&data, &["gate", "keys", "list"])["save"], json!(["robin"]));
    let saved = agent(&client, "robin", &save);
    assert!(saved.status.success(), "{}{}", String::from_utf8_lossy(&saved.stdout), String::from_utf8_lossy(&saved.stderr));
    let kept = run(&data, &["recall", "--query", "ferry"]);
    assert!(kept.to_string().contains("At dawn."), "{kept}");
}

#[test]
fn the_owner_lists_opens_closes_and_removes_kept_beings() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let (_room, _gate, address) = harbor(&data);
    let ferry = key();
    let n = nonce(&address);
    ask(&address, signed("ferry", ferry.public_key().as_ref(), &ferry, &n));
    assert_eq!(run(&data, &["gate", "keys", "open"])["new_names"], "from any computer");
    assert_eq!(run(&data, &["gate", "keys", "close"])["new_names"], "from this computer only");
    assert_eq!(run(&data, &["gate", "keys", "remove", "ferry"])["removed"], "ferry");
    assert_eq!(run(&data, &["gate", "keys", "list"])["beings"], json!([]));
    // A removed name may be taken again by a new key.
    let other = key();
    let n = nonce(&address);
    let back = ask(&address, signed("ferry", other.public_key().as_ref(), &other, &n));
    assert!(back["hits"].is_array(), "{back}");
}

#[test]
fn the_operator_takes_kept_names_only_or_no_keys_and_a_closed_gate_opens_again() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("lib");
    fs::create_dir_all(&data).unwrap();
    let (_room, _gate, address) = harbor(&data);
    let client = client(temp.path(), &address);
    let search: &[&str] = &["search", "--library", "harbor", "ferry"];
    assert!(agent(&client, "claude", search).status.success(), "a new name from the gate's own computer is kept");

    let with = |mode: &str| {
        let mut command = cmd(&data);
        command.env("LIBRARY_GATE_KEYS", mode);
        let (child, address) = common::open_gate(command);
        let path = client.join("library.json");
        fs::write(path, json!({"version":1,"libraries":{"harbor":{"name":"Harbor library","gate":address}}}).to_string()).unwrap();
        Gate(child)
    };
    let said = |name: &str| {
        let out = agent(&client, name, search);
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };
    let _kept = with("kept");
    assert!(said("claude").contains("entities/ferry.md"), "a kept name comes in");
    assert!(said("gemini").contains("keeps no new names"), "a new name stays out, also from the gate's own computer");
    let _off = with("off");
    assert!(said("claude").contains("takes no agent's own key"));
    let _slip = with("of");
    assert!(said("claude").contains("kept or off"), "a slip in the setting opens nothing");

    // Passes closed, then open again for all they were issued for.
    let token = run(&data, &["gate", "pass", "add", "writer", "--save"])["token"].as_str().unwrap().to_owned();
    let save = || ask(&address, json!({"cmd":"save","args":["q","a"],"token":token}));
    run(&data, &["gate", "pass", "close"]);
    assert!(save()["error"].is_string());
    run(&data, &["gate", "pass", "open"]);
    assert_eq!(save()["saved"], true);
}
