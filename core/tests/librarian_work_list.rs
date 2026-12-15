//! The librarian's work list: each scheduled cycle finds upkeep work in its own library, keeps it in the librarian
//! room, and closes an item once it is no longer found.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn benedict(base: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_benedict"));
    command
        .current_dir(base)
        .env("LIBRARY_CONFIG", base.join("library.json"))
        .env("LIBRARY_DB", base.join("evidence.sqlite"))
        .env("LIBRARY_PICK_SECONDS", "30")
        .env_remove("LIBRARY_DB_URL")
        .env_remove("LIBRARY_DB_URL_FILE")
        .env_remove("LIBRARY_ROOM_SOCKET")
        .env_remove("LIBRARY_JUDGE_COMMAND")
        .env_remove("LIBRARY_AGENT_COMMAND")
        .env_remove("LIBRARY_CHECK_COMMAND")
        .env_remove("LIBRARY_WORK_COMMAND")
        .env_remove("LIBRARY_PICK_COURIER");
    command
}

fn last_json(out: &Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_else(|| {
        panic!("no output; stderr: {}", String::from_utf8_lossy(&out.stderr))
    });
    serde_json::from_str(line).unwrap()
}

fn library() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    assert!(benedict(tmp.path()).args(["init", "--demo"]).output().unwrap().status.success());
    tmp
}

/// One scheduled cycle, with the check command when one is given: its status and the work-list step of its row.
fn cycle(base: &Path, check: Option<&str>) -> Value {
    match check {
        Some(check) => cycle_with(base, &[("LIBRARY_CHECK_COMMAND", check)]),
        None => cycle_with(base, &[]),
    }
}

/// One scheduled cycle with the settings given.
fn cycle_with(base: &Path, settings: &[(&str, &str)]) -> Value {
    let mut command = benedict(base);
    command.envs(settings.iter().copied());
    let row = last_json(&command.args(["librarian", "--iterations", "1"]).output().unwrap());
    assert!(row["steps"]["work_list"].is_object(), "{row}");
    json!({"status": row["status"], "list": row["steps"]["work_list"]})
}

fn items(base: &Path) -> Vec<Value> {
    let out = benedict(base).args(["librarian", "--work-list"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    last_json(&out)["items"].as_array().unwrap().clone()
}

#[test]
fn a_link_that_names_no_page_is_listed_once_and_closed_when_the_page_exists() {
    let tmp = library();
    let base = tmp.path();
    let fence = "\u{60}".repeat(3);
    let page = format!(
        "# Packing\n\nSee [[shipping]], [[Refund|the refund page]] and [[crating#sizes]].\n\n{fence}sh\n[[ -f not-a-link ]]\n{fence}\n\nInline \u{60}[[code]]\u{60} is not a link, and [[manual.pdf]] names a file.\n"
    );
    fs::write(base.join("wiki/entities/packing.md"), page).unwrap();
    let first = cycle(base, None);
    assert_eq!(first["list"]["opened"], 1, "{first}");
    assert_eq!(first["list"]["kinds"], json!({"broken_link": 1}), "{first}");
    let listed = items(base);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["kind"], "broken_link");
    assert_eq!(listed[0]["target"], "entities/packing.md");
    assert_eq!(listed[0]["detail"]["missing"], json!(["crating"]), "{listed:?}");
    let second = cycle(base, None);
    assert_eq!((&second["list"]["opened"], &second["list"]["open"]), (&json!(0), &json!(1)), "found once: {second}");
    fs::write(base.join("wiki/entities/crating.md"), "# Crating\n\nSizes of crates.\n").unwrap();
    let third = cycle(base, None);
    assert_eq!((&third["list"]["closed"], &third["list"]["open"]), (&json!(1), &json!(0)), "{third}");
    assert!(items(base).is_empty());
    let history = last_json(
        &benedict(base).args(["recall", "--question", "broken_link entities/packing.md"]).output().unwrap(),
    );
    let sources: Vec<&str> = history["records"].as_array().unwrap().iter().filter_map(|r| r["source"].as_str()).collect();
    assert_eq!(sources, ["work-list:open", "work-list:done"], "the room keeps the item's history");
}

#[test]
fn a_link_may_name_a_page_by_its_title_and_sit_in_a_table() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/crate-sizes.md"), "---\ntitle: \"Crate  sizes\"\n---\n\nSmall and large.\n").unwrap();
    let page = "# Packing\n\nSee [[crate sizes]].\n\n| page | note |\n|---|---|\n| [[shipping\\|the shipping page]] | here |\n| [[crating\\|crates]] | missing |\n";
    fs::write(base.join("wiki/entities/packing.md"), page).unwrap();
    let row = cycle(base, None);
    let listed = items(base);
    assert_eq!(listed.len(), 1, "{row} {listed:?}");
    assert_eq!(listed[0]["detail"]["missing"], json!(["crating"]), "{listed:?}");
}

#[test]
fn an_open_item_shows_what_is_found_now() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]] and [[pallets]].\n").unwrap();
    cycle(base, None);
    fs::write(base.join("wiki/entities/crating.md"), "# Crating\n\nSizes of crates.\n").unwrap();
    let row = cycle(base, None);
    assert_eq!((&row["list"]["opened"], &row["list"]["updated"], &row["list"]["open"]), (&json!(0), &json!(1), &json!(1)), "{row}");
    let listed = items(base);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["detail"]["missing"], json!(["pallets"]), "{listed:?}");
}

#[test]
fn pages_under_one_title_are_one_item() {
    let tmp = library();
    let base = tmp.path();
    fs::create_dir_all(base.join("wiki/concepts")).unwrap();
    fs::write(base.join("wiki/entities/crate-sizes.md"), "# Crate sizes\n\nSmall and large.\n").unwrap();
    fs::write(base.join("wiki/concepts/crates.md"), "# crate  Sizes\n\nAnother page.\n").unwrap();
    let row = cycle(base, None);
    assert_eq!(row["list"]["kinds"]["same_title"], 1, "{row}");
    let listed = items(base);
    let item = listed.iter().find(|i| i["kind"] == "same_title").unwrap();
    assert_eq!(item["detail"]["pages"], json!(["concepts/crates.md", "entities/crate-sizes.md"]), "{item}");
}

#[test]
fn the_check_command_adds_items_and_only_its_answer_closes_them() {
    let tmp = library();
    let base = tmp.path();
    let reports = r#"cat > asked.json; echo '{"items":[{"kind":"stale_source","target":"entities/refund.md","detail":{"source":"shelf:refund.txt"}}]}'"#;
    let row = cycle(base, Some(reports));
    assert_eq!(row["list"]["kinds"]["stale_source"], 1, "{row}");
    let asked: Value = serde_json::from_str(&fs::read_to_string(base.join("asked.json")).unwrap()).unwrap();
    assert_eq!(asked["library"], "main");
    assert!(Path::new(asked["wiki"].as_str().unwrap()).join("entities/refund.md").is_file(), "{asked}");
    let listed = items(base);
    let item = listed.iter().find(|i| i["kind"] == "stale_source").unwrap();
    assert_eq!((&item["by"], &item["detail"]["source"]), (&json!("command"), &json!("shelf:refund.txt")), "{item}");
    let unset = cycle(base, None);
    assert_eq!(unset["list"]["kinds"]["stale_source"], 1, "without the command its items wait: {unset}");
    let broken = cycle(base, Some("cat >/dev/null; exit 3"));
    assert_eq!(broken["list"]["kinds"]["stale_source"], 1, "a failed command closes nothing: {broken}");
    assert!(broken["list"]["command"]["error"].is_string(), "{broken}");
    assert_eq!(broken["status"], "warning", "{broken}");
    let own = cycle(base, Some(r#"cat >/dev/null; echo '{"items":[{"kind":"broken_link","target":"x"}]}'"#));
    assert!(own["list"]["command"]["error"].as_str().unwrap().contains("broken_link"), "{own}");
    let clean = cycle(base, Some(r#"cat >/dev/null; echo '{"items":[]}'"#));
    assert_eq!(clean["list"]["closed"], 1, "{clean}");
    assert!(items(base).iter().all(|i| i["kind"] != "stale_source"));
}

/// A command that writes the missing page, as an agent would fix the link.
fn fixer(base: &Path) -> String {
    let page = base.join("wiki/entities/crating.md");
    format!(r#"cat > fix.json; printf '# Crating\n\nSizes of crates.\n' > '{}'; echo '{{"fixed": true}}'"#, page.display())
}

#[test]
fn the_work_command_takes_an_open_item_and_the_next_look_closes_it() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let fix = fixer(base);
    let first = cycle_with(base, &[("LIBRARY_WORK_COMMAND", &fix)]);
    assert_eq!(first["list"]["fix"]["handed"].as_array().map(Vec::len), Some(1), "{first}");
    let asked: Value = serde_json::from_str(&fs::read_to_string(base.join("fix.json")).unwrap()).unwrap();
    assert_eq!((&asked["library"], &asked["item"]["kind"], &asked["item"]["target"]), (&json!("main"), &json!("broken_link"), &json!("entities/packing.md")), "{asked}");
    assert_eq!(asked["item"]["detail"]["missing"], json!(["crating"]), "{asked}");
    assert!(Path::new(asked["wiki"].as_str().unwrap()).join("entities/packing.md").is_file(), "{asked}");
    assert!(asked["how"].as_str().unwrap().contains("[[link]]"), "{asked}");
    let second = cycle_with(base, &[("LIBRARY_WORK_COMMAND", &fix)]);
    assert_eq!(second["list"]["closed"], 1, "the next look checks the fix: {second}");
    assert!(items(base).is_empty());
}

#[test]
fn an_item_handed_and_still_open_is_not_handed_again_at_once() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let idle = r#"cat > /dev/null; echo '{"fixed": false}'"#;
    let first = cycle_with(base, &[("LIBRARY_WORK_COMMAND", idle)]);
    assert_eq!(first["list"]["fix"]["handed"].as_array().map(Vec::len), Some(1), "{first}");
    let second = cycle_with(base, &[("LIBRARY_WORK_COMMAND", idle)]);
    assert_eq!(second["list"]["fix"]["handed"].as_array().map(Vec::len), Some(0), "{second}");
    assert_eq!(second["list"]["fix"]["unfixed"], 1, "{second}");
    let broken = cycle_with(base, &[("LIBRARY_WORK_COMMAND", "cat > /dev/null; exit 2")]);
    assert_eq!(broken["list"]["fix"]["handed"].as_array().map(Vec::len), Some(0), "{broken}");
}

#[test]
fn through_the_courier_an_item_waits_as_a_request() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let row = cycle_with(base, &[("LIBRARY_PICK_COURIER", "1")]);
    let waiting = row["list"]["fix"]["waiting"].as_array().cloned().unwrap_or_default();
    assert_eq!(waiting.len(), 1, "{row}");
    let asked = last_json(&benedict(base).args(["recall", "--question", &format!("fix item {}", waiting[0])]).output().unwrap());
    let sources: Vec<&str> = asked["records"].as_array().unwrap().iter().filter_map(|r| r["source"].as_str()).collect();
    assert_eq!(sources, ["courier:request"], "{asked}");
    let again = cycle_with(base, &[("LIBRARY_PICK_COURIER", "1")]);
    assert_eq!(again["list"]["fix"]["waiting"], json!(waiting), "one request, read again: {again}");
}

#[test]
fn without_a_work_command_or_the_courier_items_wait() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let row = cycle(base, None);
    assert_eq!(row["list"]["fix"]["reason"], "no LIBRARY_WORK_COMMAND", "{row}");
}

#[test]
fn a_work_round_looks_and_hands_without_the_rest_of_the_cycle() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let fix = fixer(base);
    let out = benedict(base).env("LIBRARY_WORK_COMMAND", &fix).args(["librarian", "--work-round"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let row = last_json(&out);
    assert_eq!(row["work_list"]["opened"], 1, "{row}");
    assert_eq!(row["work_list"]["fix"]["handed"].as_array().map(Vec::len), Some(1), "{row}");
    assert!(row.get("steps").is_none(), "only the work list runs: {row}");
    let again = last_json(&benedict(base).args(["librarian", "--work-round"]).output().unwrap());
    assert_eq!(again["work_list"]["closed"], 1, "{again}");
}
