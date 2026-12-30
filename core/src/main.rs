mod backup;
mod bundle;
mod care;
mod catalog;
mod embed;
mod evaluation;
mod files;
mod find;
mod follow;
mod gate;
mod hook;
mod import;
mod index_store;
mod install_journal;
mod librarian;
mod links;
mod local;
mod passage;
mod mask;
mod meeting;
mod out;
mod pick;
mod picture;
mod promote;
mod records;
mod redact;
mod secrets;
mod rooms;
mod sandbox;
mod setup;
mod transfer;
mod search_room;
mod sections;
mod share;
mod shelf;
mod shelf_git;
mod shelf_family;
mod shelf_text;
mod sorting;
mod vectors;
mod view;
mod web;
mod web_fetch;
mod web_source;
mod alive;
mod waits;
mod wizard;
mod worklist;
mod vars;
mod work;

use serde_json::json;
use std::{
    env,
    path::Path,
    process::{Command, ExitCode},
};

const HELP: &str = "Benedict — a library for agents and personas

  setup        configure Docker storage, database and memory limits
  init | add   create a central or project library
  shelf        name the shelves a library reads without Docker: shelf add NAME DIR, shelf remove NAME, shelf list;
               shelf follow NAME REPOSITORY reads a library someone shares and keeps it up to date
  index        rebuild the wiki search index
  search       search a library and the libraries it may read; --question TEXT preserves the user's
               exact words, --web adds the configured web step
  find         find words across every document that questions bring (--in QUESTION)
  read         read a wiki page or shelf:PATH (original UTF-8 text and SHA-256)
  file         promote an answered room record into the wiki with --id ID
  save         file a question, answer and --refs; --query TEXT keeps the search terms
  work         open, extend or resume a reading-room record
  record       retain a room observation
  recall       retrieve retained evidence
  activity     list which agent searched, read and saved what, without the words
  librarian    refresh the index and journal a maintenance cycle
  families     list the shelf originals that are versions or formats of one document, representative first
  evaluate     check search results against known sources
  backup       snapshot or restore the wiki
  mask         mask personal data in a text or JSON Lines file (or standard input)
  share        put the library's pages, and the text originals of its shelf, in a private git repository for someone else
               to read: the first time it shows them and waits for --yes; a document with a secret or personal data
               stays (docs/share.md)
  room         share tasks, replies and live room observations
  task         put material into a named meeting-room task once and take it out by task and key
  mail         keep replies under a topic in the meeting room and read them back
  gate         let agents elsewhere search and read with a pass (--listen HOST:PORT, pass add|list|remove)
  bundle       the library as one text for the start of a conversation: whole when it fits, else its list
  hook         what an agent's program runs around a request: it prints the library's earlier answers and
               pages for it (docs/hooks.md)
  sandbox      run a program inside this library's sandbox: it writes only this library, the account's
               other libraries are hidden (a shared library's room runs this way)
  method       read the library operating guide
  web          search the web for one question, keep the originals on the shelf, file the answer
               (what LIBRARY_WEB_CMD runs for search --web)
  import | web-source   import a skill, wiki page or public source; import vectors keeps vectors
               another system already computed (docs/embedding.md); import database moves a SQLite database to PostgreSQL
  version      print the installed Benedict version (see CHANGELOG.md)

See README.md for installation with Docker (docs/docker-setup.md) or without it (install.sh, install.ps1).";

fn usage(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "init" => "init [--config PATH] [--key KEY] [--name NAME] [--folder PROJECT | --demo]",
        "add" => "add [--config PATH] --key KEY [--name NAME]",
        "shelf" => "shelf [--config PATH] [--library KEY] (add NAME DIR | follow NAME REPOSITORY | remove NAME|unnamed | list)",
        "index" => "index [--library KEY] [--config PATH] [--original shelf:RELATIVE_PATH]",
        "method" => "method [--lang en|ko]",
        "share" => "share [--config PATH] [--library KEY] [--scope wiki|wiki+shelf] [--yes] [--allow PATH ...] [--check] REPOSITORY  (the first time it shows what would go, and --yes sends it; the scope is remembered; exit 0 none held, 1 some documents held, 2 refused)",
        "mask" => "mask [--jsonl] [FILE]  (masked text on stdout, counts on stderr)",
        "search" => {
            "search [--config PATH] [--library KEY] [--top N] [--near N] [--question ORIGINAL] [--vector MODEL:HEX] [--web] [--session ID] [--all] [--text | --json] QUERY"
        }
        "find" => "find [--config PATH] [--library KEY] [--top N] --in QUESTION [--in QUESTION ...] PATTERN",
        "read" => {
            "read [--config PATH] [--library KEY] [--question ORIGINAL] [--pages 3-5] [--lines A-B | --q WORDS | --toc] [--work ID] [--session ID] [--text | --json] (WIKI_PAGE.md | shelf:RELATIVE_PATH | --stdin ABSOLUTE_PATH)"
        }
        "save" => {
            "save [--config PATH] [--library KEY] [--query SEARCH_TERMS] [--refs SOURCES] [--file] QUESTION ANSWER"
        }
        "file" => "file [--config PATH] [--library KEY] --id RECORD [--as filing|concept]",
        "recall" => "recall [--library KEY] (--id ID | --question ORIGINAL | --query SEARCH_TERMS)",
        "record" => {
            "record --room ROOM [--library KEY] [--question ORIGINAL] [--query SEARCH_TERMS] [--answer TEXT] [--source SOURCE]"
        }
        "activity" => "activity [--library KEY] [--after ID] [--limit N]",
        "bundle" => "bundle [--config PATH] [--library KEY] [--chars N]",
        "task" => "task open NAME (meeting room MN used as TASK) | task add TASK (PATH | --stdin PATH) [--key KEY] [--summary TEXT] | task list TASK | task get TASK KEY [--lines A-B] | task put TASK SLOT (value on standard input) | task hand TASK (PATH | --stdin PATH) --ask TEXT [--key KEY] (puts material and instruction, gives the request) | task answer TASK [--fallback PATH | --stdin PATH] (the reply slot, else the printed answer as a fallback) (each with optional --library KEY)",
        "mail" => "mail put TOPIC [--from WHO] (reply on standard input) | mail get TOPIC | mail list (each with optional --library KEY)",
        "var" => "var put NAME (value on standard input) | var get NAME | var list | var eval CODE (each with optional --room ROOM --library KEY)",
        "hook" => "hook  (the hook's JSON on standard input; docs/hooks.md)",
        "work" => {
            "work open QUESTION INITIAL | work note ID JUDGMENT [SOURCE] | work condition ID CONDITION [--quote WORDS [--source PATH|RECORD_ID] | --ask QUESTION | --drop REASON] | work ran [--work ID] REASON COMMAND EXIT_CODE OUTPUT_FILE SHOWN | work show ID | work list (optional --library KEY; open and ran take --session ID)"
        }
        "room" => {
            "room (serve | ping [--embedding check] [--shelf check] | memory --room ROOM | task --question ORIGINAL --source SOURCE | open --id ID | reply --id ID --answer TEXT [--source SOURCE] | dispatch --room ROOM --question ORIGINAL | responses --id ID)"
        }
        "backup" => {
            "backup snapshot --out ARCHIVE [--config PATH] [--library KEY] | backup restore --archive ARCHIVE --target NEW_DIRECTORY"
        }
        "librarian" => {
            "librarian [--config PATH] [--library KEY] [--golden FILE] [--iterations N] [--interval SECONDS] [--backup-dir DIR] | librarian --request | librarian --work-list | librarian --work-value | librarian --work-answer | librarian --work-sort | librarian --work-round [--interval SECONDS] | librarian --pick-round [--interval SECONDS]"
        }
        "evaluate" => {
            "evaluate --golden FILE [--config PATH] [--library KEY] [--k N] [--answers FILE] [--out FILE]"
        }
        "import" => {
            "import --library KEY [--config PATH] [--approve CONFIRMATION] [--to WIKI_PAGE.md] [--replace] (wiki | skill) SOURCE | import vectors [--library KEY] --model NAME FILE|- | import database SQLITE_FILE"
        }
        "web-source" => {
            "web-source [--config PATH] [--library KEY] [--question ORIGINAL] PUBLIC_QUERY SOURCE_URL"
        }
        "web" => "web [--config PATH] (--library KEY QUESTION | KEY QUESTION)  (exit 0 filed, 2 refused, 3 means failed, 4 not filed)",
        "families" => "families [--config PATH] [--library KEY]",
        _ => return None,
    })
}

fn option(args: &mut Vec<String>, name: &str) -> Result<Option<String>, String> {
    let end = args.iter().position(|v| v == "--").unwrap_or(args.len());
    let prefix = format!("{name}=");
    let Some(i) = args[..end]
        .iter()
        .position(|v| v == name || v.starts_with(&prefix))
    else {
        return Ok(None);
    };
    let flag = args.remove(i);
    if let Some(value) = flag.strip_prefix(&prefix) {
        return Ok(Some(value.into()));
    }
    if i == args.len() {
        return Err(format!("missing value for {name}"));
    }
    Ok(Some(args.remove(i)))
}

/// Why a helper program did not start. A Windows PC often has no python3, so a missing one names the
/// feature that is off there and what would turn it on.
pub(crate) fn start_error(program: &str, feature: &str, e: std::io::Error) -> String {
    if cfg!(windows) && e.kind() == std::io::ErrorKind::NotFound {
        let fix = if program == "python3" {
            "install Python 3 as python3"
        } else {
            "check the program name in the command line"
        };
        format!("{feature} is off on this Windows PC: it runs {program}, which is not on PATH ({fix})")
    } else {
        format!("{feature}: {e}")
    }
}

/// A deployment's command line (LIBRARY_WEB_CMD, LIBRARY_SIDE_CMD, LIBRARY_WEB_SEARCH_CMD, LIBRARY_INTAKE_CMD, LIBRARY_PICTURE_CMD) ready for its arguments,
/// with the program it starts. Unix runs the line through `sh` (`"$@"` carries the arguments), so it may use
/// shell syntax. Windows has no `sh`: Benedict splits the line into words itself and starts the program directly.
pub(crate) fn command_line(line: &str) -> Result<(Command, String), String> {
    #[cfg(unix)]
    {
        let mut command = Command::new("sh");
        command.arg("-c").arg(format!("{line} \"$@\"")).arg("sh");
        Ok((command, "sh".into()))
    }
    #[cfg(not(unix))]
    {
        let words = split_words(line)?;
        let (program, rest) = words.split_first().ok_or("the command line is empty")?;
        // cmd and "powershell -Command" read their arguments as commands again, so a search word such as
        // "a & b" would run b. A program or a script file (powershell -File) receives the words as they are.
        let stem = Path::new(program)
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if stem == "cmd"
            || (matches!(stem.as_str(), "powershell" | "pwsh")
                && !rest.iter().any(|w| w.eq_ignore_ascii_case("-file")))
        {
            return Err(format!(
                "on Windows the command line starts a program or a script file (powershell -File SCRIPT), not {program} running commands"
            ));
        }
        let mut command = Command::new(on_path(program));
        command.args(rest);
        Ok((command, program.clone()))
    }
}

/// The program a bare name starts. Windows looks in System32 before PATH, where `bash` is WSL's launcher and
/// `timeout` another program, so a name without a folder is found on PATH first.
#[cfg(windows)]
pub(crate) fn on_path(program: &str) -> std::path::PathBuf {
    let path = Path::new(program);
    if path.is_absolute() || path.components().count() > 1 {
        return path.to_path_buf();
    }
    let suffixes: &[&str] = if path.extension().is_some() { &[""] } else { &[".exe", ".com", ".bat", ".cmd"] };
    for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        for suffix in suffixes {
            let candidate = dir.join(format!("{program}{suffix}"));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    path.to_path_buf()
}

/// The words of a command line: spaces and tabs separate them, and '...' or "..." keeps a space inside one word.
/// A backslash is an ordinary character, so a Windows path stays as written.
#[cfg_attr(unix, allow(dead_code))]
pub(crate) fn split_words(line: &str) -> Result<Vec<String>, String> {
    let (mut words, mut word, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (None, ' ' | '\t') => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err("the command line has an unclosed quote".into());
    }
    if started {
        words.push(word);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::split_words;

    #[test]
    fn a_command_line_splits_into_words_with_quotes_and_windows_paths() {
        let words = split_words(r#"C:\Tools\search.exe --key 'two words' "C:\Program Files\x" ''"#).unwrap();
        assert_eq!(words, [r"C:\Tools\search.exe", "--key", "two words", r"C:\Program Files\x", ""]);
        assert_eq!(split_words("  web   step ").unwrap(), ["web", "step"]);
        assert!(split_words("say 'unclosed").is_err());
        assert!(split_words("   ").unwrap().is_empty());
    }
}

/// What a request that only the retired Python compatibility adapter served gets instead: the reason, with the
/// registry fields that made it need the adapter, if any.
fn no_adapter(cmd: &str, config: &str) -> String {
    let fields = local::adapter_fields(Path::new(config));
    if fields.is_empty() {
        format!(
            "{cmd} with these options needs the Python compatibility adapter, which Benedict no longer starts; \
             see benedict {cmd} --help for the options it takes"
        )
    } else {
        format!(
            "{cmd}: the registry uses fields only the Python compatibility adapter understood ({}), and Benedict no \
             longer starts it; keep each library row to the native fields (docs/portability.md)",
            fields.join(", ")
        )
    }
}

/// The add-on program for a command Benedict does not know: `benedict-NAME` beside this program or on the PATH.
fn add_on(name: &str) -> Option<std::path::PathBuf> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return None;
    }
    let file = format!("benedict-{name}");
    let beside = env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(&file)));
    let on_path = env::var_os("PATH").into_iter().flat_map(|p| env::split_paths(&p).collect::<Vec<_>>()).map(|d| d.join(&file));
    beside.into_iter().chain(on_path).find(|p| p.is_file())
}

fn run() -> Result<i32, String> {
    let mut it = env::args().skip(1);
    let cmd = it.next().unwrap_or_else(|| "--help".into());
    let mut args: Vec<_> = it.collect();
    if args
        .iter()
        .take_while(|s| s.as_str() != "--")
        .any(|s| s == "--help" || s == "-h")
        && let Some(description) = usage(&cmd)
    {
        out::line(format!("benedict {description}"));
        return Ok(0);
    }
    match cmd.as_str() {
        "--help" | "-h" => {
            out::line(HELP);
            return Ok(0);
        }
        "version" | "--version" | "-V" => {
            out::line(json!({"version": env!("CARGO_PKG_VERSION")}));
            return Ok(0);
        }
        "backup" => {
            backup::run(&args)?;
            return Ok(0);
        }
        "mask" => {
            mask::run(&args)?;
            return Ok(0);
        }
        "setup" => {
            match args.split_first() {
                Some((sub, rest)) if sub == "question" => wizard::show(rest)?,
                Some((sub, rest)) if sub == "journal" => install_journal::run(rest)?,
                _ => setup::run(&args)?,
            }
            return Ok(0);
        }
        "work" => {
            work::run(&args)?;
            return Ok(0);
        }
        "var" => {
            vars::run(&args)?;
            return Ok(0);
        }
        "task" => {
            meeting::task(&args)?;
            return Ok(0);
        }
        "mail" => {
            meeting::mail(&args)?;
            return Ok(0);
        }
        "room" => {
            rooms::run(&args)?;
            return Ok(0);
        }
        "gate" => {
            gate::run(&args)?;
            return Ok(0);
        }
        "hook" => return Ok(hook::run()),
        "sandbox" => return sandbox::run(&args),
        "record" | "recall" | "activity" => {
            records::run(&cmd, &args)?;
            return Ok(0);
        }
        _ => {}
    }
    if usage(&cmd).is_none() {
        // An add-on: `benedict NAME …` runs `benedict-NAME` from beside this program or the PATH, so a library can
        // carry work of its own without it living in Benedict.
        if let Some(program) = add_on(&cmd) {
            let status = std::process::Command::new(&program)
                .args(&args)
                .status()
                .map_err(|e| format!("{}: {e}", program.display()))?;
            return Ok(status.code().unwrap_or(1));
        }
        return Err(format!("unknown command: {cmd}; run benedict --help"));
    }
    let default_config = env::var("LIBRARY_CONFIG").unwrap_or_else(|_| "library.json".into());
    if cmd == "find" || cmd == "bundle" {
        if cmd == "find" { find::run(&args, default_config)? } else { bundle::run(&args, default_config)? }
        return Ok(0);
    }
    let configured = args
        .iter()
        .take_while(|v| v.as_str() != "--")
        .any(|v| v == "--config" || v.starts_with("--config="));
    if !configured && cmd != "method" {
        args.splice(0..0, ["--config".into(), default_config.clone()]);
    }
    if let Some(code) = local::run(&cmd, &args)? {
        return Ok(code);
    }
    if matches!(
        cmd.as_str(),
        "file" | "save" | "add" | "init" | "shelf" | "import" | "evaluate" | "web-source" | "web" | "librarian" | "families" | "share"
    ) {
        let mut positional = args.clone();
        let config = option(&mut positional, "--config")?.unwrap_or(default_config);
        let library = option(&mut positional, "--library")?;
        let (config, key) = (Path::new(&config), library.as_deref());
        let result = match cmd.as_str() {
            "librarian" => {
                if let Some(code) = librarian::run(config, key, &positional)? {
                    return Ok(code);
                }
                None
            }
            "web-source" => Some((web_source::run(config, key, &positional)?, 0)),
            "web" => {
                // LIBRARY_WEB_CMD appends the key and the terms, so both `web KEY Q` and `web --library KEY Q` work.
                let mut rest = positional.clone();
                if let Some(k) = key {
                    rest.insert(0, k.to_string());
                }
                return web::run(config, &rest);
            }
            "evaluate" => evaluation::run(config, key, &positional)?,
            "families" => Some((shelf_family::run(config, key)?, 0)),
            "share" => Some(share::run(config, key, &positional)?),
            "file" => Some((promote::run(config, key, &positional)?, 0)),
            "import" if positional.first().is_some_and(|kind| kind == "vectors") => {
                Some((vectors::import(config, key, &positional[1..])?, 0))
            }
            "import" if positional.first().is_some_and(|kind| kind == "database") => match &positional[1..] {
                [file] => Some((transfer::import(file)?, 0)),
                _ => return Err("import database takes the SQLite file to copy, for example /data/library.sqlite3".into()),
            },
            "import" => import::run(config, key.ok_or("import requires --library")?, &positional)?
                .map(|v| (v, 0)),
            _ => catalog::run(&cmd, config, key, &positional)?.map(|v| (v, 0)),
        };
        if let Some((value, code)) = result {
            out::line(&value);
            return Ok(code);
        }
    }
    let config = option(&mut args, "--config")?.unwrap_or_else(|| "library.json".into());
    Err(no_adapter(&cmd, &config))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code as u8),
        Err(error) => {
            eprintln!("{}", json!({"error": error}));
            ExitCode::from(2)
        }
    }
}
