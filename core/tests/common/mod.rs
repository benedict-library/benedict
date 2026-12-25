//! Search goes through the room service, so a test that searches starts one.
#![allow(dead_code)]
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// A room service for one test; it stops when dropped.
pub struct Room {
    child: Child,
}

/// The room's socket in `dir`. Commands that search set LIBRARY_ROOM_SOCKET to it.
pub fn socket(dir: &Path) -> PathBuf {
    dir.join("room.sock")
}

impl Room {
    /// Start `room serve` with the environment `make` gives every command of the test,
    /// so the room and the commands use the same database and project.
    pub fn start(make: impl Fn() -> Command) -> Room {
        let child = make()
            .args(["room", "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let room = Room { child };
        let started = Instant::now();
        while !make().args(["room", "ping"]).output().unwrap().status.success() {
            assert!(started.elapsed() < Duration::from_secs(10), "room did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        room
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A gate on a port the system picks (`--listen 127.0.0.1:0`): the address is read from the gate's own first line, so
/// two tests never race for a port one of them only guessed was free.
#[allow(dead_code)]
pub fn open_gate(mut command: std::process::Command) -> (std::process::Child, String) {
    use std::io::BufRead;
    let mut child = command
        .args(["gate", "--listen", "127.0.0.1:0"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut errors = std::io::BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        assert!(errors.read_line(&mut line).unwrap() > 0, "gate ended before it opened");
        if let Some(rest) = line.strip_prefix("gate ready on ") {
            let address = rest.split(':').take(2).collect::<Vec<_>>().join(":");
            // Keep reading the gate's later lines so it never blocks on a full pipe.
            std::thread::spawn(move || for _ in errors.lines() {});
            return (child, address);
        }
    }
}
