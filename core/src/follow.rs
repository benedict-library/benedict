//! `benedict shelf follow NAME REPOSITORY`: a library someone shares (`benedict share`, docs/share.md) read as a shelf of
//! this one. The library keeps a copy of its own under `.library-state/followed`, which nobody works in, and the
//! librarian makes it what the repository holds in each scheduled cycle. Where the folder lies says that it is followed,
//! so the registry keeps the fields it has.
use crate::{local::Registry, shelf::Shelf};
use serde_json::{Map, Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Result<T> = std::result::Result<T, String>;

fn git(folder: &Path, args: &[&str]) -> Result<()> {
    let mut command = Command::new("git");
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE"] {
        command.env_remove(name);
    }
    let out = command
        .arg("-C")
        .arg(folder)
        // What came from someone else makes no link here, and no line end is changed. Long names: Windows.
        .args(["-c", "core.symlinks=false", "-c", "core.autocrlf=false", "-c", "core.longpaths=true"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| crate::start_error("git", "shelf follow", e))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The folder that holds the followed copies of a library, as the registry writes it.
fn home(config: &Path, key: &str) -> Result<PathBuf> {
    let config = std::path::absolute(config).map_err(|e| e.to_string())?;
    Ok(config.parent().ok_or("config needs a directory")?.join(".library-state").join("followed").join(key))
}

/// Whether a shelf's folder is a copy this library follows.
pub fn followed(config: &Path, key: &str, folder: &Path) -> bool {
    let home = home(config, key).ok().and_then(|h| crate::files::real_path(h).ok());
    home.is_some_and(|home| folder.parent() == Some(home.as_path()))
}

/// What the repository holds now, and only that: a text its owner took out of the history is not fetched. A history
/// written again is followed too, since nobody works in this copy.
fn update(folder: &Path) -> Result<()> {
    git(folder, &["fetch", "--quiet", "--depth", "1", "--no-tags", "origin", "HEAD"])?;
    git(folder, &["reset", "--quiet", "--hard", "FETCH_HEAD"])
}

/// The first copy. A repository that cannot be read leaves nothing behind.
pub fn start(config: &Path, key: &str, name: &str, repository: &str) -> Result<PathBuf> {
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', '=', '\n']) {
        return Err(format!("invalid shelf name: {name}"));
    }
    crate::share::public_page(repository)?;
    let repository = if Path::new(repository).is_dir() {
        crate::files::real_path(repository).map_err(|e| format!("{repository}: {e}"))?.to_str().ok_or("the folder's path is not UTF-8")?.to_owned()
    } else {
        repository.to_owned()
    };
    let folder = home(config, key)?.join(name);
    if folder.exists() {
        return Err(format!("{name} is followed already; remove it first (shelf remove {name})"));
    }
    fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let first = || -> Result<()> {
        git(&folder, &["init", "--quiet"])?;
        git(&folder, &["remote", "add", "--", "origin", &repository])?;
        update(&folder)
    };
    match first() {
        Ok(()) => Ok(folder),
        Err(e) => {
            stop(&folder)?;
            Err(e)
        }
    }
}

/// The copy goes; the repository it came from is not touched.
pub fn stop(folder: &Path) -> Result<()> {
    fs::remove_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))
}

/// The librarian's step: every followed copy of the library brought up to date. None when it follows no one. One that does
/// not answer keeps what came before and is tried again in the next cycle.
pub fn step(config: &Path, key: &str) -> Option<(Value, bool)> {
    let shelf = Registry::open(config).and_then(|r| r.shelf(key)).ok()??;
    let Shelf::Named(shelves) = shelf else { return None };
    let (mut told, mut failed) = (Map::new(), false);
    for (name, folder) in shelves.iter().filter(|(_, folder)| followed(config, key, folder)) {
        told.insert(name.clone(), match update(folder) {
            Ok(()) => json!({"status": "ok"}),
            Err(error) => {
                failed = true;
                json!({"status": "failed", "error": error})
            }
        });
    }
    (!told.is_empty()).then(|| (Value::Object(told), failed))
}
