//! A shelf that is a git project: the documents are the ones git counts as part of it.
use crate::shelf::{Original, Shelf, compose_hangul, open_original};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

type Result<T> = std::result::Result<T, String>;

/// A project's folder, its name and the fields that make it the shelf of a library kept in `library`.
pub fn project(folder: &str, library: &Path) -> Result<(PathBuf, String, Value)> {
    let folder = crate::files::real_path(folder).map_err(|e| format!("{folder}: {e}"))?;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    // The library would find its own records and pages as documents of the project.
    if library.ancestors().find_map(|p| crate::files::real_path(p).ok()).is_some_and(|l| l.starts_with(&folder)) {
        return Err(format!("{} holds the library itself; name the project's folder", folder.display()));
    }
    let name = folder.file_name().map_or_else(|| "Project".into(), |n| n.to_string_lossy().into_owned());
    // A decision deep in a long document is found by its part; the whole document is indexed by words as well.
    let mut row = json!({"shelf_root":folder.to_str().ok_or("the folder's path is not UTF-8")?, "shelf_passages":true});
    if inside(&folder) {
        row["shelf_git"] = true.into();
    }
    Ok((folder, name, row))
}

/// The number of the project's documents, which a person is told; the index also counts the parts of long ones.
pub fn count(row: &Value, root: &Path) -> Result<u64> {
    let mut documents = 0;
    self::documents(row, &Shelf::Folder(root.to_path_buf()), &mut |_, _| {
        documents += 1;
        Ok(())
    })?;
    Ok(documents)
}

/// Whether the folder lies in a git work tree. Without git on the computer it counts as a plain folder.
fn inside(root: &Path) -> bool {
    git(root, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|out| out.status.success() && out.stdout.starts_with(b"true"))
}

/// The text documents of a library's shelf: git's when the registry row says `shelf_git`, else every one in the folder.
pub fn documents(row: &Value, shelf: &Shelf, visit: &mut dyn FnMut(String, String) -> Result<()>) -> Result<()> {
    match shelf.root() {
        Some(root) if row["shelf_git"] == true => each(root, visit),
        _ => crate::shelf::each(shelf, visit),
    }
}

/// Hand each text document to `visit` as `shelf::each` does: tracked ones and new ones git does not ignore, so installed
/// packages and build output stay out. One that is listed and gone is left out.
fn each(root: &Path, visit: &mut dyn FnMut(String, String) -> Result<()>) -> Result<()> {
    for name in names(root)? {
        let name = compose_hangul(&name);
        if let Ok(Original::Text(text, _)) = open_original(&Shelf::Folder(root.to_path_buf()), &name) {
            let text = text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text);
            visit(format!("shelf:{name}"), text)?;
        }
    }
    Ok(())
}

/// The paths of those documents as git writes them.
fn names(root: &Path) -> Result<Vec<String>> {
    let out = git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    if !out.status.success() {
        return Err(format!("git ls-files in {}: {}", root.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    let all = String::from_utf8_lossy(&out.stdout);
    Ok(all.split('\0').filter(|name| document(name) && !name.split('/').any(|part| part.starts_with('.'))).map(str::to_owned).collect())
}

fn document(name: &str) -> bool {
    matches!(Path::new(name).extension().and_then(|e| e.to_str()), Some("md" | "txt"))
}

/// Adds to `hash` the path, size and modified time of each document of a project folder, so a document that is written,
/// changed or deleted changes the mark without being read. Other shelves are followed by the schedule alone: a large one
/// on a network drive is too much to list twice a minute.
pub fn mark(row: &Value, shelf: Option<&Shelf>, hash: &mut Sha256) -> Result<()> {
    let Some(root) = shelf.and_then(Shelf::root).filter(|_| row["shelf_passages"] == true) else { return Ok(()) };
    let mut names = if row["shelf_git"] == true { names(root)? } else { listed(root) };
    names.sort();
    for name in names {
        let Ok(now) = root.join(&name).symlink_metadata() else { continue };
        let modified = now.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok());
        hash.update(format!("{name}\0{}\0{}\0", now.len(), modified.map_or(0, |m| m.as_nanos())));
    }
    Ok(())
}

/// The documents of a folder without git. What cannot be listed now is left out and seen at a later look.
fn listed(root: &Path) -> Vec<String> {
    let (mut found, mut folders) = (Vec::new(), vec![String::new()]);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(root.join(&folder)).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(kind) = entry.file_type().ok().filter(|_| !name.starts_with('.')) else { continue };
            if kind.is_dir() {
                folders.push(format!("{folder}{name}/"));
            } else if kind.is_file() && document(&name) {
                found.push(format!("{folder}{name}"));
            }
        }
    }
    found
}

/// Started from a git hook, git would otherwise answer for that repository instead of this folder's.
fn git(root: &Path, args: &[&str]) -> Result<Output> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .map_err(|e| format!("git: {e}"))
}
