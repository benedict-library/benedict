use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;
type Result<T> = std::result::Result<T, String>;
fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub fn atomic(path: &Path, bytes: &[u8], create: bool) -> Result<()> {
    write_atomic(path, bytes, create, None)
}

/// Bound wiki pages can be opened by the installer even when Docker writes as another UID.
pub fn wiki_page(path: &Path, bytes: &[u8], root: &Path) -> Result<()> {
    write_atomic(path, bytes, false, wiki_user(root)?)
}

fn wiki_user(root: &Path) -> Result<Option<u32>> {
    if root != Path::new("/data/wiki") {
        return Ok(None);
    }
    let user = std::env::var("LIBRARY_WIKI_USER")
        .ok()
        .map(|v| v.parse::<u32>().map_err(io))
        .transpose()?;
    Ok(user.filter(|id| Some(*id) != effective_user()))
}

/// The real path of an existing file. Windows' canonical form starts with \\?\ (a verbatim path), which
/// users never type and which prints oddly; a drive path drops it. Every path Benedict compares comes from here,
/// so all of them have the same form, and the standard library adds the prefix again where a long path needs it.
pub fn real_path(path: impl AsRef<Path>) -> std::io::Result<std::path::PathBuf> {
    let real = fs::canonicalize(path)?;
    #[cfg(windows)]
    if let Some(rest) = real.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && rest.as_bytes().get(1..3) == Some(b":\\".as_slice())
    {
        return Ok(std::path::PathBuf::from(rest));
    }
    Ok(real)
}

/// The effective user ID; Windows has none, so a bound wiki is never shared with another user there.
pub fn effective_user() -> Option<u32> {
    #[cfg(unix)]
    return Some(rustix::process::geteuid().as_raw());
    #[cfg(not(unix))]
    None
}

/// Make a rename or a new file in `dir` durable. Unix syncs the directory; Windows cannot open a
/// directory as a file, and NTFS journals the directory entry itself.
pub fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return File::open(dir).and_then(|f| f.sync_all());
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

pub fn create_wiki_page(path: &Path, bytes: &[u8], root: &Path) -> Result<()> {
    write_atomic(path, bytes, true, wiki_user(root)?)
}

pub fn probe_wiki(root: &Path) -> Result<()> {
    let probe = NamedTempFile::new_in(root).map_err(|e| format!("wiki is not writable: {e}"))?;
    if let Some(uid) = wiki_user(root)? {
        grant_wiki_access(probe.path(), uid)?;
    }
    probe.close().map_err(io)
}

/// The access ACL as Linux keeps it in the `system.posix_acl_access` attribute: version 2, then entries of tag,
/// permissions and id, sorted by tag. Writing it ourselves needs no `setfacl` (package acl) on the host.
#[cfg(target_os = "linux")]
const ACL_XATTR: &str = "system.posix_acl_access";

#[cfg(target_os = "linux")]
fn wiki_acl(uid: u32) -> Vec<u8> {
    const UNDEFINED: u32 = u32::MAX;
    // USER_OBJ rw-, USER uid rw-, GROUP_OBJ ---, MASK rw-, OTHER ---
    let entries = [(0x01u16, 6u16, UNDEFINED), (0x02, 6, uid), (0x04, 0, UNDEFINED), (0x10, 6, UNDEFINED), (0x20, 0, UNDEFINED)];
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, perm, id) in entries {
        acl.extend(tag.to_le_bytes());
        acl.extend(perm.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    acl
}

#[cfg(target_os = "linux")]
fn grant_wiki_access(path: &Path, uid: u32) -> Result<()> {
    rustix::fs::setxattr(path, ACL_XATTR, &wiki_acl(uid), rustix::fs::XattrFlags::empty()).map_err(|e| {
        format!("cannot grant the host user access to the wiki page ({e}); check filesystem ACL support")
    })
}

#[cfg(not(target_os = "linux"))]
fn grant_wiki_access(path: &Path, uid: u32) -> Result<()> {
    let status = std::process::Command::new("setfacl")
        .args([
            "--set",
            &format!("u::rw-,u:{uid}:rw-,g::---,m::rw-,o::---"),
            "--",
        ])
        .arg(path)
        .status()
        .map_err(io)?;
    if !status.success() {
        return Err(
            "cannot grant the host user access to the wiki page; check filesystem ACL support"
                .into(),
        );
    }
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8], create: bool, wiki_user: Option<u32>) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = NamedTempFile::new_in(parent).map_err(io)?;
    temp.write_all(bytes).map_err(io)?;
    if let Ok(meta) = fs::metadata(path) {
        temp.as_file()
            .set_permissions(meta.permissions())
            .map_err(io)?;
    }
    if let Some(uid) = wiki_user {
        // Preserve ACLs as well as mode bits when replacing a previously shared page.
        if path.exists() {
            let status = std::process::Command::new("cp")
                .args(["--attributes-only", "--preserve=mode", "--"])
                .arg(path)
                .arg(temp.path())
                .status()
                .map_err(io)?;
            if !status.success() {
                return Err("could not preserve wiki page permissions".into());
            }
        } else {
            grant_wiki_access(temp.path(), uid)?;
        }
    }
    temp.as_file().sync_all().map_err(io)?;
    if create {
        temp.persist_noclobber(path)
    } else {
        temp.persist(path)
    }
    .map_err(io)?;
    sync_dir(parent).map_err(io)
}

pub fn lock(path: &Path) -> Result<File> {
    // Windows locks only a handle opened for reading or writing; append access alone is refused.
    let f = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(path)
        .map_err(io)?;
    f.lock().map_err(io)?;
    Ok(f)
}

pub fn no_link(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Ok(m) if m.is_symlink() => Err(format!("refusing symlink: {}", path.display())),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(e)),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// The ACL entries of a file as (tag, permissions, id), read from the kernel without `getfacl`.
    fn acl_entries(p: &Path) -> Vec<(u16, u16, u32)> {
        let mut buf = vec![0u8; 256];
        let n = rustix::fs::getxattr(p, ACL_XATTR, &mut buf[..]).unwrap();
        assert_eq!(u32::from_le_bytes(buf[0..4].try_into().unwrap()), 2);
        buf[4..n]
            .chunks(8)
            .map(|e| (u16::from_le_bytes([e[0], e[1]]), u16::from_le_bytes([e[2], e[3]]), u32::from_le_bytes([e[4], e[5], e[6], e[7]])))
            .collect()
    }

    #[test]
    fn shared_filing_access_survives_replacement_and_settings_stay_private() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("filing.md");
        let uid = if rustix::process::geteuid().as_raw() == 12345 {
            12346
        } else {
            12345
        };
        write_atomic(&page, b"first", false, Some(uid)).unwrap();
        let first = acl_entries(&page);
        assert!(first.contains(&(0x02, 6, uid)), "user {uid} rw-: {first:?}");
        assert!(first.iter().any(|e| e.0 == 0x04 && e.1 == 0), "group ---: {first:?}");
        assert!(first.iter().any(|e| e.0 == 0x20 && e.1 == 0), "other ---: {first:?}");
        // The kernel took the ACL: the group bits now show its mask (rw-) and others have nothing.
        assert_eq!(page.metadata().unwrap().permissions().mode() & 0o777, 0o660);
        write_atomic(&page, b"second", false, Some(uid)).unwrap();
        assert_eq!(fs::read(&page).unwrap(), b"second");
        assert_eq!(acl_entries(&page), first);
        let settings = dir.path().join("settings");
        atomic(&settings, b"private", true).unwrap();
        assert_eq!(
            settings.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
