mod common;
use serde_json::Value;
use std::{fs, process::Command};

// A night job puts a page at its own path, and replaces a page only after approving that exact version.
#[test]
fn an_imported_page_can_land_at_its_path_and_replace_the_previewed_version() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let make = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root)
            .env("LIBRARY_CONFIG", root.join("library.json"))
            .env("LIBRARY_ROOM_SOCKET", common::socket(root))
            .current_dir(root);
        command
    };
    let run = |args: &[&str]| make().args(args).output().unwrap();
    let ok = |args: &[&str]| -> Value {
        let output = run(args);
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).unwrap()
    };
    ok(&["init"]);
    let _room = common::Room::start(make);
    let src = root.join("incoming");
    fs::create_dir(&src).unwrap();
    let page = src.join("Acme.md");
    let import = |extra: &[&str]| {
        let mut args = vec!["import", "--library", "main"];
        args.extend(extra);
        args.extend(["wiki", page.to_str().unwrap()]);
        let plan = ok(&args);
        let token = plan["confirmation"].as_str().unwrap().to_string();
        let mut cmd = args.clone();
        cmd.extend(["--approve", token.as_str()]);
        let out = run(&cmd);
        (plan, out)
    };
    let target = root.join("wiki/entities/companies/Acme.md");

    fs::write(&page, "# Acme\nFirst witness of the quarry.").unwrap();
    let (plan, out) = import(&["--to", "entities/companies/Acme.md"]);
    assert_eq!(plan["to"], "entities/companies/Acme.md");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(fs::read_to_string(&target).unwrap().contains("First witness"));
    assert!(ok(&["read", "entities/companies/Acme.md"])["text"].as_str().unwrap().contains("quarry"));

    fs::write(&page, "# Acme\nSecond witness of the quarry.").unwrap();
    let (_, kept) = import(&["--to", "entities/companies/Acme.md"]);
    assert!(!kept.status.success(), "a differing page needs --replace");
    assert!(fs::read_to_string(&target).unwrap().contains("First witness"));

    let (plan, out) = import(&["--to", "entities/companies/Acme.md", "--replace"]);
    assert_eq!(plan["replace"], true);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let done: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(done["status"], "replaced");
    assert!(fs::read_to_string(&target).unwrap().contains("Second witness"));
    let previous = done["previous"].as_str().unwrap();
    assert!(fs::read_to_string(previous).unwrap().contains("First witness"));

    // An approval binds the page it replaces: a change after the preview stops the import.
    fs::write(&page, "# Acme\nThird witness.").unwrap();
    let args = ["import", "--library", "main", "--to", "entities/companies/Acme.md", "--replace", "wiki", page.to_str().unwrap()];
    let plan = ok(&args);
    fs::write(&target, "# Acme\nEdited by someone else.").unwrap();
    let mut cmd = args.to_vec();
    cmd.extend(["--approve", plan["confirmation"].as_str().unwrap()]);
    assert!(!run(&cmd).status.success());
    assert!(fs::read_to_string(&target).unwrap().contains("someone else"));

    for bad in ["../outside.md", ".hidden/a.md", "entities/a.txt"] {
        let out = run(&["import", "--library", "main", "--to", bad, "wiki", page.to_str().unwrap()]);
        assert!(!out.status.success(), "{bad} must be refused");
    }
}

// A night job's pages arrive as one folder: they land at their paths and the index is rebuilt once.
#[test]
fn a_folder_of_pages_lands_at_their_paths_in_one_import() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let make = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root)
            .env("LIBRARY_CONFIG", root.join("library.json"))
            .env("LIBRARY_ROOM_SOCKET", common::socket(root))
            .current_dir(root);
        command
    };
    let run = |args: &[&str]| make().args(args).output().unwrap();
    let ok = |args: &[&str]| -> Value {
        let output = run(args);
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).unwrap()
    };
    ok(&["init"]);
    let _room = common::Room::start(make);
    fs::create_dir_all(root.join("wiki/entities/companies")).unwrap();
    fs::write(root.join("wiki/entities/companies/Beta.md"), "# Beta\nOld note.").unwrap();
    let src = root.join("night");
    fs::create_dir_all(src.join("entities/companies")).unwrap();
    fs::create_dir_all(src.join("entities/investors")).unwrap();
    fs::write(src.join("entities/companies/Beta.md"), "# Beta\nNew harbor note.").unwrap();
    fs::write(src.join("entities/investors/Gamma.md"), "# Gamma\nFirst lighthouse note.").unwrap();
    let args = ["import", "--library", "main", "--to", ".", "--replace", "wiki", src.to_str().unwrap()];
    let plan = ok(&args);
    assert_eq!(plan["pages"].as_array().unwrap().len(), 2);
    let token = plan["confirmation"].as_str().unwrap().to_string();
    let mut cmd = args.to_vec();
    cmd.extend(["--approve", token.as_str()]);
    let done = ok(&cmd);
    assert_eq!(done["pages"].as_array().unwrap().len(), 2);
    assert!(fs::read_to_string(root.join("wiki/entities/companies/Beta.md")).unwrap().contains("harbor"));
    assert!(ok(&["read", "entities/investors/Gamma.md"])["text"].as_str().unwrap().contains("lighthouse"));
    let hits = ok(&["search", "lighthouse"]);
    assert_eq!(hits["hits"][0]["path"], "entities/investors/Gamma.md");
    let bare = run(&["import", "--library", "main", "wiki", src.to_str().unwrap()]);
    assert!(!bare.status.success(), "a folder import needs --to");
}
