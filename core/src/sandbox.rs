//! A library that several people or agents use (a shared library, `LIBRARY_SHARED=1`) runs inside the operating
//! system's sandbox, without administrator rights: the programs inside may write only the library's own folder (and
//! folders named with `--write`), everything else stays read-only, and the account's other libraries are hidden.
//! Linux uses bubblewrap (`bwrap`), macOS `sandbox-exec`, Windows a low-integrity token in a job object. When the
//! sandbox cannot be set up, Benedict stops and says why; it never runs a shared library without the boundary.
//!
//!   benedict sandbox [--write DIR]... -- PROGRAM [ARGS...]
//!
//! The account's libraries are listed one folder per line in `~/.config/benedict/libraries`
//! (`%LOCALAPPDATA%\benedict\libraries` on Windows); the installers keep that list.
use std::{
    env,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;

/// Set for the program inside the sandbox, so a room started there does not wrap itself again.
const INSIDE: &str = "BENEDICT_SANDBOXED";

/// Whether this library is shared and so must run inside the sandbox.
pub fn wanted() -> bool {
    env::var("LIBRARY_SHARED").is_ok_and(|v| v == "1") && env::var_os(INSIDE).is_none()
}

/// The account's own Benedict folder: the list of its libraries, and the keys its agents prove themselves with.
pub(crate) fn account_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|b| b.join("benedict"))
}

/// The file that lists the account's libraries.
pub fn list_file() -> Option<PathBuf> {
    account_dir().map(|d| d.join("libraries"))
}

fn real(path: &Path) -> Option<PathBuf> {
    crate::files::real_path(path).ok()
}

/// The other libraries of the account: listed folders that exist and are neither this library nor around it.
fn others(own: &Path) -> Vec<PathBuf> {
    let text = list_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    let mut out: Vec<PathBuf> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter_map(|l| real(Path::new(l)))
        .filter(|p| p != own && !own.starts_with(p) && !p.starts_with(own))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The folders the programs inside may write: the library's own folder, the room socket's folder, and those named.
fn writable(own: &Path, named: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = vec![own.to_path_buf()];
    if let Some(socket) = crate::rooms::socket_path() {
        let socket = crate::rooms::socket_file(&socket)?;
        if let Some(dir) = socket.parent().and_then(real) {
            out.push(dir);
        }
    }
    if let Some(db) = env::var_os("LIBRARY_DB").map(PathBuf::from)
        && let Some(dir) = db.parent().filter(|d| !d.as_os_str().is_empty()).and_then(real)
    {
        out.push(dir);
    }
    for dir in named {
        out.push(real(dir).ok_or_else(|| format!("--write {}: no such folder", dir.display()))?);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// `benedict sandbox [--write DIR]... -- PROGRAM [ARGS...]`
pub fn run(args: &[String]) -> Result<i32> {
    const USAGE: &str = "usage: benedict sandbox [--write DIR]... -- PROGRAM [ARGS...]";
    let mut named = Vec::new();
    let mut rest = args;
    loop {
        match rest {
            [flag, dir, tail @ ..] if flag == "--write" => {
                named.push(PathBuf::from(dir));
                rest = tail;
            }
            [dash, program @ ..] if dash == "--" && !program.is_empty() => {
                return exec(program, &named);
            }
            _ => return Err(USAGE.into()),
        }
    }
}

/// Run `program` inside the sandbox of this library (the folder of LIBRARY_CONFIG) and give back its exit code.
pub fn exec(program: &[String], named: &[PathBuf]) -> Result<i32> {
    let own = real(&crate::rooms::data_dir()).ok_or("the library folder does not exist")?;
    let hide = others(&own);
    let write = writable(&own, named)?;
    platform::run(&own, &write, &hide, program)
}

/// Start this same program again, inside the sandbox, with the same arguments; used by a shared room and gate.
pub fn again(args: &[&str]) -> Result<i32> {
    let me = env::current_exe().map_err(|e| format!("cannot find this program: {e}"))?;
    let mut program = vec![me.to_string_lossy().into_owned()];
    program.extend(args.iter().map(|a| a.to_string()));
    exec(&program, &[])
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{INSIDE, Result};
    use std::{path::Path, process::Command};

    pub const MISSING: &str = "a shared library runs inside a sandbox, and this Linux has no usable bwrap \
(bubblewrap): install it (for example `apt install bubblewrap`) or set the library up without --shared; Benedict \
does not run a shared library without the boundary";

    pub fn run(own: &Path, write: &[std::path::PathBuf], hide: &[std::path::PathBuf], program: &[String]) -> Result<i32> {
        let _ = own;
        let mut c = Command::new("bwrap");
        c.args(["--die-with-parent", "--unshare-pid", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
        for dir in write {
            c.arg("--bind").arg(dir).arg(dir);
        }
        for dir in hide {
            c.arg("--tmpfs").arg(dir).arg("--remount-ro").arg(dir);
        }
        c.args(["--setenv", INSIDE, "1", "--"]).args(program);
        match c.status() {
            Ok(status) => Ok(status.code().unwrap_or(1)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(MISSING.into()),
            Err(e) => Err(format!("bwrap: {e}")),
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{INSIDE, Result};
    use std::{path::Path, process::Command};

    fn quoted(path: &Path) -> String {
        format!("\"{}\"", path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""))
    }

    /// Later rules win in a sandbox profile: deny every write, allow the library's folders and the user's own
    /// temporary folder, then deny reading the other libraries.
    pub fn profile(write: &[std::path::PathBuf], hide: &[std::path::PathBuf]) -> String {
        let mut p = String::from("(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write*");
        for dir in write {
            p += &format!(" (subpath {})", quoted(dir));
        }
        if let Some(tmp) = std::env::var_os("TMPDIR").and_then(|t| crate::files::real_path(t).ok()) {
            p += &format!(" (subpath {})", quoted(&tmp));
        }
        p += " (literal \"/dev/null\") (literal \"/dev/tty\") (regex #\"^/dev/fd/\"))\n";
        for dir in hide {
            p += &format!("(deny file-read* file-write* (subpath {}))\n", quoted(dir));
        }
        p
    }

    pub fn run(own: &Path, write: &[std::path::PathBuf], hide: &[std::path::PathBuf], program: &[String]) -> Result<i32> {
        let _ = own;
        let tool = Path::new("/usr/bin/sandbox-exec");
        if !tool.exists() {
            return Err("a shared library runs inside a sandbox, and this Mac has no /usr/bin/sandbox-exec; \
Benedict does not run a shared library without the boundary"
                .into());
        }
        // sandbox-exec replaces this process (and then itself) with the program, so the room keeps one process: stopping
        // it stops what runs in the sandbox. A child would be left serving when only its parent was stopped.
        use std::os::unix::process::CommandExt;
        let e = Command::new(tool).arg("-p").arg(profile(write, hide)).args(program).env(INSIDE, "1").exec();
        Err(format!("sandbox-exec: {e}"))
    }
}

#[cfg(windows)]
mod platform {
    use super::{INSIDE, Result};
    use std::{
        ffi::{OsStr, c_void},
        mem::{size_of, zeroed},
        os::windows::ffi::OsStrExt,
        path::{Path, PathBuf},
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, GetLastError, HANDLE, LocalFree},
        Security::{
            ACL, Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW,
            SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW}, DuplicateTokenEx, GetLengthSid,
            GetSecurityDescriptorSacl, LABEL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
            SID_AND_ATTRIBUTES, SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
            TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
            TokenPrimary,
        },
        System::{
            Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
            },
            Threading::{
                CREATE_SUSPENDED, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, INFINITE,
                OpenProcessToken, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOW,
                WaitForSingleObject,
            },
        },
    };

    /// The integrity attribute of a token's mandatory label (winnt.h SE_GROUP_INTEGRITY).
    const SE_GROUP_INTEGRITY: u32 = 0x20;

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain([0]).collect()
    }

    fn failed(what: &str) -> String {
        format!("sandbox: {what} failed (Windows error {})", unsafe { GetLastError() })
    }

    /// Put a mandatory integrity label on a folder and what it holds (SDDL, for example S:(ML;OICI;NW;;;LW)).
    fn label(path: &Path, sddl: &str) -> Result<()> {
        unsafe {
            let mut sd: PSECURITY_DESCRIPTOR = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(OsStr::new(sddl)).as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) == 0 {
                return Err(failed("reading the label"));
            }
            let (mut present, mut defaulted) = (0, 0);
            let mut sacl: *mut ACL = null_mut();
            GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted);
            let name = wide(path.as_os_str());
            let rc = SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, LABEL_SECURITY_INFORMATION, null_mut(), null_mut(), null(), sacl);
            LocalFree(sd as _);
            if rc != ERROR_SUCCESS {
                return Err(format!("sandbox: labelling {} failed (Windows error {rc})", path.display()));
            }
        }
        Ok(())
    }

    /// A copy of this process's token at low integrity: it can read what the user can, but write only objects
    /// labelled low, and not read objects labelled no-read-up.
    unsafe fn low_token() -> Result<HANDLE> {
        unsafe {
            let mut own: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY, &mut own) == 0 {
                return Err(failed("opening the token"));
            }
            let mut low: HANDLE = null_mut();
            let ok = DuplicateTokenEx(own, 0, null(), SecurityImpersonation, TokenPrimary, &mut low);
            CloseHandle(own);
            if ok == 0 {
                return Err(failed("copying the token"));
            }
            let mut sid: PSID = null_mut();
            if ConvertStringSidToSidW(wide(OsStr::new("S-1-16-4096")).as_ptr(), &mut sid) == 0 {
                CloseHandle(low);
                return Err(failed("the low integrity SID"));
            }
            let mandatory = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid, Attributes: SE_GROUP_INTEGRITY } };
            let ok = SetTokenInformation(low, TokenIntegrityLevel, &mandatory as *const _ as *const c_void, size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(sid));
            LocalFree(sid as _);
            if ok == 0 {
                CloseHandle(low);
                return Err(failed("lowering the token"));
            }
            Ok(low)
        }
    }

    /// One argument quoted the way the C runtime reads a command line back.
    fn quote(arg: &str) -> String {
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            return arg.to_owned();
        }
        let mut out = String::from("\"");
        let mut slashes = 0;
        for c in arg.chars() {
            match c {
                '\\' => slashes += 1,
                '"' => {
                    out += &"\\".repeat(slashes * 2 + 1);
                    out.push('"');
                    slashes = 0;
                }
                _ => {
                    out += &"\\".repeat(slashes);
                    out.push(c);
                    slashes = 0;
                }
            }
        }
        out += &"\\".repeat(slashes * 2);
        out.push('"');
        out
    }

    pub fn run(own: &Path, write: &[PathBuf], hide: &[PathBuf], program: &[String]) -> Result<i32> {
        let _ = own;
        // The library's folders take a low label so the low process may write them; the other libraries take a
        // medium label that low processes may not read.
        for dir in write {
            label(dir, "S:(ML;OICI;NW;;;LW)")?;
        }
        for dir in hide {
            label(dir, "S:(ML;OICI;NRNWNX;;;ME)")?;
        }
        let line: Vec<String> = program.iter().map(|a| quote(a)).collect();
        let mut line = wide(OsStr::new(&line.join(" ")));
        // SAFETY: the variable is set before the child starts and no other thread reads the environment here.
        unsafe { std::env::set_var(INSIDE, "1") };
        unsafe {
            let token = low_token()?;
            let mut si: STARTUPINFOW = zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            si.dwFlags = STARTF_USESTDHANDLES;
            si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
            si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
            si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
            let mut pi: PROCESS_INFORMATION = zeroed();
            let started = CreateProcessAsUserW(token, null(), line.as_mut_ptr(), null(), null(), 1, CREATE_SUSPENDED, null(), null(), &si, &mut pi);
            CloseHandle(token);
            if started == 0 {
                return Err(failed("starting the program at low integrity"));
            }
            // The job ends the program when this process ends, so nothing is left running outside the sandbox.
            let job = CreateJobObjectW(null(), null());
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if job.is_null()
                || SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as *const c_void, size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) == 0
                || AssignProcessToJobObject(job, pi.hProcess) == 0
            {
                let e = failed("the job object");
                windows_sys::Win32::System::Threading::TerminateProcess(pi.hProcess, 1);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                return Err(e);
            }
            ResumeThread(pi.hThread);
            WaitForSingleObject(pi.hProcess, INFINITE);
            let mut code = 1u32;
            GetExitCodeProcess(pi.hProcess, &mut code);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            CloseHandle(job);
            Ok(code as i32)
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    use super::Result;
    pub fn run(_: &std::path::Path, _: &[std::path::PathBuf], _: &[std::path::PathBuf], _: &[String]) -> Result<i32> {
        Err("a shared library needs a sandbox this system does not have; Benedict does not run it without one".into())
    }
}

