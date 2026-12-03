//! A library in a deep folder still starts its room: a Unix socket path is limited to about a hundred bytes, so a
//! longer one is reached through a short name under the user's runtime folder.
#![cfg(unix)]
mod common;
use std::process::Command;

#[test]
fn a_room_socket_in_a_deep_folder_still_serves() {
    let temp = tempfile::tempdir().unwrap();
    let deep = temp.path().join("a-library-folder-with-a-long-name").join("inside-another-long-folder-name").join("and-one-more-for-length");
    std::fs::create_dir_all(&deep).unwrap();
    let socket = deep.join("rooms.sock");
    assert!(socket.as_os_str().len() > 108, "{}", socket.display());
    let make = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_benedict"));
        cmd.env("LIBRARY_ROOM_SOCKET", &socket)
            .env("LIBRARY_DB", deep.join("rooms.sqlite"))
            .env_remove("LIBRARY_DB_URL")
            .env_remove("LIBRARY_CONFIG")
            .env("LIBRARY_PROJECT", "test-project");
        cmd
    };
    let _room = common::Room::start(make);
    let ping = make().args(["room", "ping"]).output().unwrap();
    assert!(ping.status.success(), "{}", String::from_utf8_lossy(&ping.stderr));
}

