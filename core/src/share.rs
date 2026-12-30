//! `benedict share`: put a library's documents in a private git repository for someone else to read (docs/share.md).
//! The first time it makes everything ready, shows it and waits for one yes (`--yes`): the pages the library made and,
//! when it has a shelf, its text originals. `--scope` chooses otherwise. Every document is read once, checked and only
//! then handed to git, so one that holds a secret value or personal data never enters the repository or its history. A
//! repository anyone can read is refused each time.
use crate::{files, local::Registry, redact, secrets, shelf::Shelf, shelf_git};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

type Result<T> = std::result::Result<T, String>;

const BRANCH: &str = "refs/heads/main";
const SCOPES: &str = "what to share is --scope wiki (the pages the library made; they may quote its originals) or \
                      --scope wiki+shelf (those and the text originals of the shelf)";
const NEXT: &str = "nothing is sent yet: show the library's owner scope, shared and held in one question, and after a yes give \
                    the same command with --yes; held documents and files_left stay either way, so they need no question of their own";

/// One document as it was read: where it goes in the repository, and why it may not go.
struct Document {
    place: String,
    bytes: Vec<u8>,
    why: Vec<&'static str>,
    lines: Vec<usize>,
}

struct Asked {
    scope: Option<String>,
    allow: Vec<String>,
    check: bool,
    yes: bool,
    repository: String,
}

fn options(args: &[String]) -> Result<Asked> {
    let (mut scope, mut allow, mut check, mut yes, mut repository) = (None, Vec::new(), false, false, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().cloned().ok_or(format!("missing value for {name}"));
        match arg.as_str() {
            "--check" => check = true,
            "--yes" => yes = true,
            "--scope" => scope = Some(value("--scope")?),
            "--allow" => allow.push(value("--allow")?),
            other if other.starts_with('-') => return Err(format!("unknown option for share: {other}")),
            other if repository.is_none() => repository = Some(other.to_owned()),
            _ => return Err("share takes one REPOSITORY".into()),
        }
    }
    if let Some(scope) = &scope
        && !["wiki", "wiki+shelf"].contains(&scope.as_str())
    {
        return Err(SCOPES.into());
    }
    let repository = repository.ok_or("share needs the REPOSITORY's address")?;
    Ok(Asked { scope, allow, check, yes, repository })
}

/// The page that shows whether anyone may read the repository; none for a folder on this computer.
pub(crate) fn public_page(repository: &str) -> Result<Option<String>> {
    let refused = || "share takes the address of a repository: https://HOST/OWNER/NAME.git, git@HOST:OWNER/NAME.git or a folder";
    let page = |host: &str, path: &str| {
        let path = path.trim_matches('/').trim_end_matches(".git");
        (!host.is_empty() && !path.is_empty()).then(|| format!("https://{host}/{path}.git"))
    };
    if Path::new(repository).is_dir() {
        return Ok(None);
    }
    let address = match url::Url::parse(repository) {
        Ok(url) if matches!(url.scheme(), "https" | "http") => {
            // It would be kept in the library's files and shown in git's messages.
            if !url.username().is_empty() || url.password().is_some() {
                return Err("the address holds a login; leave it out and let git ask its own credential store".into());
            }
            Some(repository.trim_end_matches('/').to_owned()).map(|r| if r.ends_with(".git") { r } else { r + ".git" })
        }
        Ok(url) if url.scheme() == "ssh" && url.password().is_none() => page(url.host_str().unwrap_or(""), url.path()),
        // git@HOST:OWNER/NAME.git
        _ if !repository.contains("::") && !repository.contains("//") && !repository.starts_with('-') => repository
            .split_once(':')
            .and_then(|(login, path)| page(login.rsplit('@').next().unwrap_or(""), path)),
        _ => None,
    };
    address.map(Some).ok_or_else(|| refused().into())
}

/// Ask the server as someone without a login. Only its "no" lets the documents go.
fn refuse_public(page: &str) -> Result<()> {
    let unknown = |why: String| format!("could not tell whether anyone can read this repository, so nothing was sent: {why}");
    let status = reqwest::blocking::Client::builder()
        .connect_timeout(crate::web_fetch::CONNECT_WAIT)
        .user_agent("git/2 (benedict share)")
        .build()
        .and_then(|client| client.get(format!("{page}/info/refs?service=git-upload-pack")).send())
        .map_err(|e| unknown(e.without_url().to_string()))?
        .status();
    match status.as_u16() {
        401 | 404 => Ok(()),
        200..=299 => Err("this repository is public: anyone can read it, so nothing was sent; make it private first".into()),
        _ => Err(unknown(format!("the server answered {status}"))),
    }
}

/// A signed login token (JWT), known by its shape alone.
fn token() -> &'static Regex {
    static TOKEN: OnceLock<Regex> = OnceLock::new();
    TOKEN.get_or_init(|| Regex::new(r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}").expect("a fixed pattern"))
}

/// A password as people write it in notes and tables. A record may say these words of other things, so the common rules
/// leave them; here a document only waits until its owner has looked.
fn written(text: &str) -> bool {
    static WRITTEN: OnceLock<Regex> = OnceLock::new();
    let find = WRITTEN.get_or_init(|| {
        Regex::new(
            r#"(?i)(?:비밀번호|패스워드|비번|암호|password|passwd|passphrase|(?:\b|_)pwd?\b)(?:은|는)?[\s"'\x60*]*(?P<says>[:=|]?)[\s"'\x60*|]*(?P<v>[!-~&&[^\s|"'\x60*]]{4,})"#,
        )
        .expect("a fixed pattern")
    });
    find.captures_iter(text).any(|found| {
        let value = &found["v"];
        // A variable, a path or an address is where it comes from.
        !value.starts_with(['$', '<', '{', '[', '(', '/', '.', '~', '%'])
            && !value.starts_with("http")
            && value.bytes().any(|b| b.is_ascii_digit())
            && (!found["says"].is_empty() || value.bytes().any(|b| b.is_ascii_alphabetic()))
    })
}

fn has_secret(text: &str) -> bool {
    secrets::mask(text) != text || token().is_match(text) || written(text)
}

/// Why a document may not go, and the lines to look at. The values themselves are never shown.
fn look(name: &str, bytes: &[u8]) -> (Vec<&'static str>, Vec<usize>) {
    let Some(text) = std::str::from_utf8(bytes).ok().filter(|t| !t.contains('\0')) else {
        return (vec!["not text"], Vec::new());
    };
    let mut why = Vec::new();
    if has_secret(text) || has_secret(name) {
        why.push("secret");
    }
    let mut kinds: BTreeSet<_> = redact::mask_counted(text).1.into_keys().collect();
    kinds.extend(redact::mask_counted(name).1.into_keys());
    why.extend(kinds);
    let mut lines = Vec::new();
    if !why.is_empty() {
        lines.extend(text.lines().enumerate().filter(|(_, l)| has_secret(l) || !redact::mask_counted(l).1.is_empty()).map(|(n, _)| n + 1));
        // A key over several lines and a table's column are seen only in the whole text.
        if lines.is_empty() {
            let clean = redact::mask_counted(&secrets::mask(text)).0;
            lines.extend(text.lines().zip(clean.lines()).position(|(a, b)| a != b).map(|n| n + 1));
        }
    }
    (why, lines)
}

/// The documents of the wiki (md and txt, as on a shelf), by their path in it, and in `left` how many other files stay.
/// Hidden ones are not looked at. A link is not followed: it may lead out of the library.
fn wiki(root: &Path, inside: &str, found: &mut BTreeMap<String, Document>, left: &mut usize) -> Result<()> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let folder = root.join(inside);
    for entry in fs::read_dir(&folder).map_err(|e| failed(&folder, e))? {
        let entry = entry.map_err(|e| failed(&folder, e))?;
        let path = entry.path();
        let name = entry.file_name().into_string().map_err(|_| format!("{}: the name is not UTF-8", path.display()))?;
        if name.starts_with('.') {
            continue;
        }
        let name = if inside.is_empty() { name } else { format!("{inside}/{name}") };
        let kind = entry.file_type().map_err(|e| failed(&path, e))?;
        if kind.is_dir() {
            wiki(root, &name, found, left)?;
            continue;
        }
        if !path.extension().is_some_and(|e| e == "md" || e == "txt") {
            *left += 1;
            continue;
        }
        let (bytes, why, lines) = if kind.is_file() {
            let bytes = fs::read(&path).map_err(|e| failed(&path, e))?;
            let (why, lines) = look(&name, &bytes);
            (bytes, why, lines)
        } else {
            (Vec::new(), vec!["a link"], Vec::new())
        };
        found.insert(name.clone(), Document { place: format!("wiki/{name}"), bytes, why, lines });
    }
    Ok(())
}

/// The text originals a search of the library reads. Gives how many others stay, when that is known: those that are not
/// text, those `LIBRARY_SHELF_PRIVATE` keeps by name only and those of a library this one follows, which are not its own.
fn shelf(
    registry: &Registry,
    key: &str,
    private: Option<&crate::shelf_text::Private>,
    found: &mut BTreeMap<String, Document>,
) -> Result<Option<usize>> {
    let Some(shelf) = registry.shelf(key)? else { return Ok(Some(0)) };
    let row = &registry.rows[key];
    let followed: Vec<String> = match &shelf {
        Shelf::Named(shelves) => shelves
            .iter()
            .filter(|(_, folder)| crate::follow::followed(&registry.path, key, folder))
            .map(|(name, _)| format!("{name}/"))
            .collect(),
        _ => Vec::new(),
    };
    let mut texts = 0;
    shelf_git::documents(row, &shelf, &mut |name, text| {
        let path = name.strip_prefix("shelf:").unwrap_or(&name);
        if private.is_some_and(|p| p.hides(path)) || followed.iter().any(|f| path.starts_with(f.as_str())) {
            return Ok(());
        }
        texts += 1;
        let (why, lines) = look(path, text.as_bytes());
        found.insert(name.clone(), Document { place: format!("shelf/{path}"), bytes: text.into_bytes(), why, lines });
        Ok(())
    })?;
    if row["shelf_git"] == true {
        return Ok(None);
    }
    let mut all = 0;
    crate::shelf::each_file(&shelf, &["*".into()], &mut |_, _, _| all += 1)?;
    Ok(Some(all - texts))
}

/// The library's own store of what it shared. Nothing is ever fetched into it, so a commit it holds is one it made.
struct Store {
    git: PathBuf,
    index: PathBuf,
}

impl Store {
    fn run<S: AsRef<OsStr>>(&self, work: Option<&Path>, input: &[u8], args: &[S]) -> Result<String> {
        let mut command = Command::new("git");
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE"] {
            command.env_remove(name);
        }
        command.arg("--git-dir").arg(&self.git);
        if let Some(work) = work {
            command.arg("--work-tree").arg(work).current_dir(work);
        }
        // The account's name and address in git's settings are not part of what is shared.
        for who in ["AUTHOR", "COMMITTER"] {
            command.env(format!("GIT_{who}_NAME"), "Benedict").env(format!("GIT_{who}_EMAIL"), "share@benedict.invalid");
        }
        let mut child = command
            // Windows: a page with a long name in a deep folder passes 260 characters.
            .args(["-c", "core.longpaths=true", "-c", "core.autocrlf=false", "-c", "core.safecrlf=false", "-c", "gc.auto=0"])
            .args(args)
            .env("GIT_INDEX_FILE", &self.index)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| crate::start_error("git", "share", e))?;
        // The writer ends with its input, so git reads all of it while its own output is taken.
        let mut stdin = child.stdin.take().ok_or("git takes no input")?;
        let input = input.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let out = child.wait_with_output().map_err(|e| format!("git: {e}"))?;
        let _ = writer.join();
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            let name = args.first().map(|a| a.as_ref().to_string_lossy().into_owned()).unwrap_or_default();
            Err(format!("git {name}: {}", String::from_utf8_lossy(&out.stderr).trim()))
        }
    }

    /// The commit the repository's main branch is at. One that this library did not make is not written over.
    fn tip(&self, repository: &str) -> Result<Option<String>> {
        let heads = self.run(None, b"", &["ls-remote", "--heads", "--", repository])?;
        let main = heads.lines().find_map(|l| l.split_once('\t').filter(|(_, name)| *name == BRANCH).map(|(id, _)| id.to_owned()));
        let ours = match &main {
            Some(id) => self.run(None, b"", &["cat-file", "-e", &format!("{id}^{{commit}}")]).is_ok(),
            None => heads.trim().is_empty(),
        };
        if ours {
            Ok(main)
        } else {
            Err("the repository holds commits this library did not make, so nothing was sent; share into an empty repository of its own".into())
        }
    }

    /// path → "MODE ID" of each file of a commit.
    fn files(&self, commit: &str) -> Result<BTreeMap<String, String>> {
        let out = self.run(None, b"", &["ls-tree", "-r", "-z", commit])?;
        // MODE blob ID, a tab, PATH
        Ok(out
            .split('\0')
            .filter_map(|l| l.split_once('\t'))
            .filter_map(|(about, path)| {
                let mut about = about.split(' ');
                Some((path.to_owned(), format!("{} {}", about.next()?, about.nth(1)?)))
            })
            .collect())
    }
}

pub fn run(config: &Path, key: Option<&str>, args: &[String]) -> Result<(Value, i32)> {
    let Asked { scope, allow, check, yes, repository } = options(args)?;
    let registry = Registry::open(config)?;
    registry.simple()?;
    let key = registry.key(key)?;
    let root = registry.root(key)?;
    let page = public_page(&repository)?;

    let state = std::path::absolute(config).map_err(|e| e.to_string())?;
    let state = state.parent().ok_or("config needs a directory")?.join(".library-state");
    files::no_link(&state)?;
    let id = format!("{:x}", Sha256::digest(format!("{key}\0{repository}")));
    let home = state.join("share").join(&id[..16]);
    fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let _lock = files::lock(&home.join("lock"))?;

    // What was chosen for this repository before: {"repository", "scope", "allowed": {path: sha256}}.
    let chosen = home.join("share.json");
    let before: Value = match fs::read(&chosen) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", chosen.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("{}: {e}", chosen.display())),
    };
    let said = scope.or_else(|| before["scope"].as_str().map(str::to_owned));
    let has_shelf = registry.shelf(key)?.is_some();
    // Nobody has said yet what goes to this repository: it is all the library has, and it waits for a yes.
    let ask = said.is_none() && !yes;
    let scope = said.unwrap_or_else(|| if has_shelf { "wiki+shelf" } else { "wiki" }.to_owned());
    let mut allowed: Map<String, Value> = before["allowed"].as_object().cloned().unwrap_or_default();

    let mut documents = BTreeMap::new();
    let mut left = 0;
    wiki(&root, "", &mut documents, &mut left)?;
    let mut others = None;
    let mut kept_by_name = None;
    if scope == "wiki+shelf" {
        let private = crate::shelf_text::private_of(config)?;
        others = shelf(&registry, key, private.as_ref(), &mut documents)?;
        kept_by_name = Some(private.map(|p| p.pattern().to_owned()));
    }
    for name in &allow {
        let document = documents.get(name).filter(|d| d.why != ["a link"]).ok_or(format!("--allow names no document to share: {name}"))?;
        allowed.insert(name.clone(), format!("{:x}", Sha256::digest(&document.bytes)).into());
    }
    let (go, held): (Vec<_>, Vec<_>) = documents
        .iter()
        .partition(|(name, d)| d.why.is_empty() || allowed.get(*name).is_some_and(|sha| *sha == format!("{:x}", Sha256::digest(&d.bytes))));
    let mut answer = json!({
        "library": key,
        "repository": repository,
        "scope": scope,
        "shared": go.len(),
        "sent": false,
        "files_left": left,
        "held": held.iter().map(|(name, d)| json!({
            "path": redact::mask_counted(&secrets::mask(name)).0, "why": d.why, "lines": d.lines,
        })).collect::<Vec<_>>(),
    });
    if let Some(others) = others {
        answer["originals_left"] = others.into();
    }
    if scope == "wiki+shelf" {
        answer["originals"] = go.iter().filter(|(_, d)| d.place.starts_with("shelf/")).count().into();
        if !has_shelf {
            answer["shelf"] = "none".into();
        }
    }
    if let Some(pattern) = kept_by_name {
        answer["kept_by_name"] = pattern.into();
    }
    if !held.is_empty() {
        answer["hint"] = "a held document stays and the others go; to share it too, take the value out, or give --allow PATH when the library's owner wants it as it is now".into();
    }
    let code = i32::from(!held.is_empty());
    if check {
        return Ok((answer, code));
    }

    if let Some(page) = page {
        refuse_public(&page)?;
    }
    let store = Store { git: home.join("store.git"), index: home.join("index") };
    if !store.git.is_dir() {
        store.run(None, b"", &["init", "-q", "--bare"])?;
    }
    let tip = store.tip(&repository)?;
    if ask {
        answer["next"] = NEXT.into();
        return Ok((answer, code));
    }
    let choice = json!({"repository": repository, "scope": scope, "allowed": allowed});
    files::atomic(&chosen, format!("{choice:#}\n").as_bytes(), false)?;

    // The index is made anew from what passed. A held document stays in the repository as it was last sent.
    let earlier = tip.as_deref().map(|tip| store.files(tip)).transpose()?.unwrap_or_default();
    let staged = tempfile::tempdir_in(&home).map_err(|e| e.to_string())?;
    for (_, document) in &go {
        let path = staged.path().join(&document.place);
        fs::create_dir_all(path.parent().ok_or("a document needs a folder")?).map_err(|e| e.to_string())?;
        fs::write(&path, &document.bytes).map_err(|e| format!("{}: {e}", document.place))?;
    }
    store.run(None, b"", &["read-tree", "--empty"])?;
    store.run(Some(staged.path()), b"", &["add", "--all", "--force", "."])?;
    let kept: String = held.iter().filter_map(|(_, d)| Some(format!("{}\t{}\0", earlier.get(&d.place)?, d.place))).collect();
    store.run(None, kept.as_bytes(), &["update-index", "-z", "--index-info"])?;
    let tree = store.run(None, b"", &["write-tree"])?.trim().to_owned();
    let now = store.files(&tree)?;
    let removed = earlier.keys().filter(|path| !now.contains_key(*path)).count();
    answer["changed"] = now.iter().filter(|(path, id)| earlier.get(*path) != Some(id)).count().into();
    answer["removed"] = removed.into();
    if removed > 0 {
        answer["note"] = "a removed document is no longer in the repository's files but stays in its history".into();
    }
    if now == earlier {
        return Ok((answer, code));
    }
    let message = format!("Share {} documents", now.len());
    let mut commit = vec!["commit-tree", tree.as_str(), "-m", message.as_str()];
    if let Some(tip) = &tip {
        commit.extend(["-p", tip]);
    }
    let commit = store.run(None, b"", &commit)?.trim().to_owned();
    // Without force: a commit someone else pushed since the look above makes git refuse this one.
    store.run(None, b"", &["push", "--quiet", "--", &repository, &format!("{commit}:{BRANCH}")])?;
    answer["sent"] = true.into();
    answer["commit"] = commit.into();
    Ok((answer, code))
}
