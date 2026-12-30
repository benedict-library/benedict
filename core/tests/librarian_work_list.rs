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
        .env_remove("LIBRARY_SORT_COMMAND")
        .env_remove("LIBRARY_SORT_LIMIT")
        .env_remove("LIBRARY_SOURCE_LIMIT")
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

/// Three pages, each with a link that names no page, found in three rounds: oats first, then bolts, then crates.
fn three_items(base: &Path) {
    for (page, missing) in [("oats", "silo"), ("bolts", "bin"), ("crates", "pallet")] {
        fs::write(base.join(format!("wiki/entities/{page}.md")), format!("# {page}\n\nSee [[{missing}]].\n")).unwrap();
        cycle(base, None);
    }
}

fn targets(base: &Path) -> Vec<String> {
    items(base).iter().map(|i| i["target"].as_str().unwrap().to_owned()).collect()
}

/// `librarian --work-value` with the values given for pages, by the number of their items.
fn value(base: &Path, values: &[(&str, f64)]) -> Output {
    use std::io::Write;
    let listed = items(base);
    let rows: Vec<Value> = values
        .iter()
        .map(|(page, value)| {
            let item = listed.iter().find(|i| i["target"] == format!("entities/{page}.md")).unwrap();
            json!({"id": item["id"], "value": value, "by": "code", "why": "a test"})
        })
        .collect();
    give(base, &json!({"items": rows}).to_string(), |child, text| child.write_all(text).unwrap())
}

fn give(base: &Path, text: &str, write: impl FnOnce(&mut std::process::ChildStdin, &[u8])) -> Output {
    let mut child = benedict(base)
        .args(["librarian", "--work-value"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    write(child.stdin.as_mut().unwrap(), text.as_bytes());
    child.wait_with_output().unwrap()
}

#[test]
fn items_without_a_value_are_listed_and_handed_newest_first() {
    let tmp = library();
    let base = tmp.path();
    three_items(base);
    assert_eq!(targets(base), ["entities/crates.md", "entities/bolts.md", "entities/oats.md"]);
    let row = cycle_with(base, &[("LIBRARY_WORK_COMMAND", "cat > fix.json; echo '{}'")]);
    assert_eq!(row["list"]["fix"]["handed"].as_array().map(Vec::len), Some(1), "{row}");
    let asked: Value = serde_json::from_str(&fs::read_to_string(base.join("fix.json")).unwrap()).unwrap();
    assert_eq!(asked["item"]["target"], "entities/crates.md", "{asked}");
}

#[test]
fn the_most_valued_item_is_listed_and_handed_first() {
    let tmp = library();
    let base = tmp.path();
    three_items(base);
    let out = value(base, &[("oats", 0.4), ("bolts", 0.9)]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(last_json(&out)["valued"], 2);
    assert_eq!(targets(base), ["entities/bolts.md", "entities/oats.md", "entities/crates.md"], "an item without a value waits behind");
    let listed = items(base);
    assert_eq!((&listed[0]["value"]["value"], &listed[0]["value"]["by"]), (&json!(0.9), &json!("code")), "{listed:?}");
    assert!(listed[2].get("value").is_none(), "{listed:?}");
    let row = cycle_with(base, &[("LIBRARY_WORK_COMMAND", "cat > fix.json; echo '{}'")]);
    assert_eq!(row["list"]["fix"]["handed"].as_array().map(Vec::len), Some(1), "{row}");
    let asked: Value = serde_json::from_str(&fs::read_to_string(base.join("fix.json")).unwrap()).unwrap();
    assert_eq!(asked["item"]["target"], "entities/bolts.md", "{asked}");
}

#[test]
fn a_later_value_replaces_an_earlier_one_and_stays_when_the_item_is_found_with_other_details() {
    let tmp = library();
    let base = tmp.path();
    three_items(base);
    value(base, &[("oats", 0.4), ("bolts", 0.9)]);
    value(base, &[("oats", 0.95)]);
    fs::write(base.join("wiki/entities/oats.md"), "# oats\n\nSee [[silo]] and [[mill]].\n").unwrap();
    let row = cycle(base, None);
    assert_eq!(row["list"]["updated"], 1, "{row}");
    assert_eq!(targets(base)[0], "entities/oats.md");
    assert_eq!(items(base)[0]["value"]["value"], 0.95);
}

#[test]
fn a_value_that_is_not_a_share_or_names_no_open_item_is_refused() {
    let tmp = library();
    let base = tmp.path();
    three_items(base);
    let out = value(base, &[("oats", 0.4), ("bolts", 1.5)]);
    assert!(!out.status.success(), "a value outside 0 to 1");
    assert!(items(base).iter().all(|i| i.get("value").is_none()), "one wrong row keeps none");
    use std::io::Write;
    let out = give(base, r#"{"items":[{"id":999999,"value":0.5,"by":"code"}]}"#, |child, text| child.write_all(text).unwrap());
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = last_json(&out);
    assert_eq!((&said["valued"], &said["not_open"]), (&json!(0), &json!([999999])), "an item closed meanwhile is passed over: {said}");
}

/// A sorter that keeps what it was asked and answers `reply`.
fn sorter(reply: &str) -> String {
    format!("cat >> sorted.json; echo >> sorted.json; echo '{reply}'")
}

fn asked(base: &Path) -> Vec<Value> {
    fs::read_to_string(base.join("sorted.json")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn what_code_or_a_judge_can_settle_is_written_by_the_librarian_and_never_handed_out() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/crates.md"), "# Crates\n\nSizes.\n").unwrap();
    let page = "# Packing\n\nSee [[crate sizes]], [[crate sizes|the sizes]] and [[a wish|wishes]].\n\n| a |\n|---|\n| [[crate sizes]] |\n\n`[[crate sizes]]` stays.\n";
    fs::write(base.join("wiki/entities/packing.md"), page).unwrap();
    let sort = sorter(r#"{"hand":"judge","why":"one page has these words","replace":[{"word":"crate sizes","page":"entities/crates.md"},{"word":"a wish","page":null}]}"#);
    let settings = [("LIBRARY_SORT_LIMIT", "4"), ("LIBRARY_SORT_COMMAND", sort.as_str()), ("LIBRARY_WORK_COMMAND", "cat > fix.json; echo '{}'")];
    let first = cycle_with(base, &settings);
    assert_eq!(first["list"]["sort"]["hands"], json!({"judge": 1}), "{first}");
    assert_eq!(first["list"]["fix"]["handed"], json!([]), "settled work is not handed out: {first}");
    assert!(!base.join("fix.json").exists());
    let now = fs::read_to_string(base.join("wiki/entities/packing.md")).unwrap();
    assert_eq!(now, "# Packing\n\nSee [[entities/crates|crate sizes]], [[entities/crates|the sizes]] and wishes.\n\n| a |\n|---|\n| [[entities/crates\\|crate sizes]] |\n\n`[[crate sizes]]` stays.\n");
    let question = &asked(base)[0];
    assert_eq!((&question["task"], &question["item"]["kind"]), (&json!("sort a work-list item"), &json!("broken_link")), "{question}");
    assert!(question["hands"]["agent"].is_string() && question["how"].is_string(), "{question}");
    let kept = last_json(&benedict(base).args(["recall", "--query", "librarian/work-hand"]).output().unwrap());
    let kept: Value = serde_json::from_str(kept["records"][0]["answer"].as_str().unwrap()).unwrap();
    assert_eq!((&kept["hand"], &kept["why"]), (&json!("judge"), &json!("one page has these words")), "{kept}");
    assert_eq!(kept["lines"][0][0], "See [[crate sizes]], [[crate sizes|the sizes]] and [[a wish|wishes]].", "the line before is kept: {kept}");
    let second = cycle_with(base, &settings);
    assert_eq!((&second["list"]["closed"], &second["list"]["open"]), (&json!(1), &json!(0)), "{second}");
}

#[test]
fn an_item_left_for_an_agent_is_sorted_once_and_handed_out() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let sort = sorter(r#"{"hand":"agent","why":"two pages may be meant"}"#);
    let settings = [("LIBRARY_SORT_LIMIT", "4"), ("LIBRARY_SORT_COMMAND", sort.as_str())];
    let first = cycle_with(base, &settings);
    assert_eq!(first["list"]["sort"]["hands"], json!({"agent": 1}), "{first}");
    let listed = items(base);
    assert_eq!((&listed[0]["hand"]["hand"], &listed[0]["hand"]["why"]), (&json!("agent"), &json!("two pages may be meant")), "{listed:?}");
    cycle_with(base, &settings);
    assert_eq!(asked(base).len(), 1, "asked once while the item stays as it is");
    let handed = cycle_with(base, &[settings[0], settings[1], ("LIBRARY_WORK_COMMAND", "cat > fix.json; echo '{}'")]);
    assert_eq!(handed["list"]["fix"]["handed"].as_array().map(Vec::len), Some(1), "{handed}");
}

#[test]
fn a_half_settled_item_keeps_the_rest_for_an_agent() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[a wish]] and [[crating]].\n").unwrap();
    let sort = sorter(r#"{"hand":"judge","why":"no page is meant by a wish","replace":[{"word":"a wish","page":null}]}"#);
    let settings = [("LIBRARY_SORT_LIMIT", "4"), ("LIBRARY_SORT_COMMAND", sort.as_str())];
    let first = cycle_with(base, &settings);
    assert_eq!(first["list"]["sort"]["hands"], json!({"agent": 1}), "a word is left: {first}");
    cycle_with(base, &settings);
    let listed = items(base);
    assert_eq!(listed[0]["detail"]["missing"], json!(["crating"]), "{listed:?}");
    assert_eq!(listed[0]["hand"]["hand"], "agent", "the rest is not asked again: {listed:?}");
    assert_eq!(asked(base).len(), 1);
}

#[test]
fn an_answer_the_librarian_cannot_use_leaves_the_page_alone_and_goes_to_an_agent() {
    for reply in [
        r#"{"hand":"judge","why":"x","replace":[{"word":"crating","page":"entities/nowhere.md"}]}"#,
        r#"{"hand":"judge","why":"x","replace":[{"word":"crating","page":"../library.json"}]}"#,
        r#"{"hand":"judge","why":"x","replace":[{"word":"shipping","page":null}]}"#,
        r#"{"hand":"someone"}"#,
    ] {
        let tmp = library();
        let base = tmp.path();
        let page = "# Packing\n\nSee [[crating]] and [[shipping]].\n";
        fs::write(base.join("wiki/entities/packing.md"), page).unwrap();
        let sort = sorter(reply);
        let row = cycle_with(base, &[("LIBRARY_SORT_LIMIT", "4"), ("LIBRARY_SORT_COMMAND", sort.as_str())]);
        assert_eq!(row["list"]["sort"]["hands"], json!({"agent": 1}), "{reply}: {row}");
        assert_eq!(fs::read_to_string(base.join("wiki/entities/packing.md")).unwrap(), page, "{reply}");
        assert!(items(base)[0]["hand"]["why"].as_str().unwrap().contains("could not be used"), "{reply}");
    }
}

#[test]
fn a_sorter_that_fails_is_asked_again_and_nothing_is_handed_out_unsorted() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let row = cycle_with(base, &[("LIBRARY_SORT_LIMIT", "4"), ("LIBRARY_SORT_COMMAND", "cat >/dev/null; exit 3"), ("LIBRARY_WORK_COMMAND", "cat > fix.json; echo '{}'")]);
    assert_eq!(row["list"]["sort"]["failed"].as_array().map(Vec::len), Some(1), "{row}");
    assert_eq!(row["list"]["fix"]["handed"], json!([]), "{row}");
    assert!(items(base)[0]["hand"].is_null());
}

#[test]
fn through_the_courier_a_sort_waits_as_a_request() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let row = cycle_with(base, &[("LIBRARY_SORT_LIMIT", "4"), ("LIBRARY_PICK_COURIER", "1")]);
    let waiting = row["list"]["sort"]["waiting"].as_array().cloned().unwrap_or_default();
    assert_eq!(waiting.len(), 1, "{row}");
    assert_eq!(row["list"]["fix"]["waiting"], json!([]), "an unsorted item is not handed out: {row}");
    let asked = last_json(&benedict(base).args(["recall", "--question", &format!("sort item {}", waiting[0])]).output().unwrap());
    assert_eq!(asked["records"][0]["source"], "courier:request", "{asked}");
}

#[test]
fn a_work_limit_of_zero_sorts_and_hands_out_nothing() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    let sort = sorter(r#"{"hand":"agent","why":"someone has to read"}"#);
    let row = cycle_with(base, &[("LIBRARY_WORK_LIMIT", "0"), ("LIBRARY_SORT_LIMIT", "4"), ("LIBRARY_SORT_COMMAND", sort.as_str()), ("LIBRARY_PICK_COURIER", "1")]);
    assert_eq!(row["list"]["sort"]["hands"], json!({"agent": 1}), "{row}");
    assert_eq!((&row["list"]["fix"]["handed"], &row["list"]["fix"]["waiting"]), (&json!([]), &json!([])), "{row}");
}

#[test]
fn an_agent_settles_an_item_through_the_librarian_and_a_wrong_answer_changes_nothing() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/crates.md"), "# Crates\n\nSizes.\n").unwrap();
    let page = "# Packing\n\nSee [[crating]] and [[a wish]].\n";
    fs::write(base.join("wiki/entities/packing.md"), page).unwrap();
    cycle(base, None);
    let id = items(base)[0]["id"].clone();
    let answer = |given: Value| {
        let mut child = benedict(base).env("LIBRARY_AGENT", "helper").args(["librarian", "--work-answer"])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), given.to_string().as_bytes()).unwrap();
        last_json(&child.wait_with_output().unwrap())
    };
    for (id, replace) in [(id.clone(), json!([{"word": "crating", "page": "entities/nowhere.md"}])), (id.clone(), json!([])), (json!(999999), json!([{"word": "crating", "page": null}]))] {
        let told = answer(json!({"items": [{"id": id, "why": "x", "replace": replace}]}));
        assert_eq!((told["settled"].as_array().map(Vec::len), told["refused"].as_array().map(Vec::len)), (Some(0), Some(1)), "{told}");
    }
    assert_eq!(fs::read_to_string(base.join("wiki/entities/packing.md")).unwrap(), page);
    let told = answer(json!({"items": [{"id": id, "why": "crates are what crating means", "replace": [{"word": "crating", "page": "entities/crates.md"}, {"word": "a wish", "page": null}]}]}));
    assert_eq!(told["settled"][0]["left"], json!([]), "{told}");
    assert_eq!(fs::read_to_string(base.join("wiki/entities/packing.md")).unwrap(), "# Packing\n\nSee [[entities/crates|crating]] and a wish.\n");
    let kept = last_json(&benedict(base).args(["recall", "--query", "librarian/work-hand"]).output().unwrap());
    assert_eq!(kept["records"][0]["agent"], "helper", "{kept}");
    assert_eq!(cycle(base, None)["list"]["closed"], 1);
}

#[test]
fn a_sort_alone_settles_the_list_as_it_stands_without_a_look() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[a wish]].\n").unwrap();
    cycle(base, None);
    fs::write(base.join("wiki/entities/later.md"), "# Later\n\nSee [[nowhere]].\n").unwrap();
    let sort = sorter(r#"{"hand":"judge","why":"no page is meant","replace":[{"word":"a wish","page":null}]}"#);
    let alone = |limit: &str| benedict(base).env("LIBRARY_SORT_LIMIT", limit).env("LIBRARY_SORT_COMMAND", &sort).args(["librarian", "--work-sort"]).output().unwrap();
    assert_eq!(last_json(&alone("4"))["sort"]["hands"], json!({"judge": 1}));
    assert_eq!(fs::read_to_string(base.join("wiki/entities/packing.md")).unwrap(), "# Packing\n\nSee a wish.\n");
    assert_eq!(items(base).len(), 1, "the settled item closes at the next look, and a new page is found then");
    assert!(!alone("0").status.success());
}

#[test]
fn a_link_fixed_during_a_look_does_not_come_back() {
    let tmp = library();
    let base = tmp.path();
    fs::write(base.join("wiki/entities/packing.md"), "# Packing\n\nSee [[crating]].\n").unwrap();
    fs::write(base.join("wiki/entities/bolts.md"), "# Bolts\n\nSee [[bin]] and [[tray]].\n").unwrap();
    // The check command runs after the documents are read and before the list is written.
    let fixes = r#"printf '# Packing\n\nSee crating.\n' > wiki/entities/packing.md; printf '# Bolts\n\nSee bin and [[tray]].\n' > wiki/entities/bolts.md; echo '{"items": []}'"#;
    let row = cycle(base, Some(fixes));
    let listed = items(base);
    assert_eq!(listed.len(), 1, "{row} {listed:?}");
    assert_eq!((&listed[0]["target"], &listed[0]["detail"]["missing"]), (&json!("entities/bolts.md"), &json!(["tray"])));
}

/// The originals listed as new, with one cycle that looks for up to `limit` of them.
fn new_sources(base: &Path, limit: &str, more: &[(&str, &str)]) -> (Value, Vec<String>) {
    let row = cycle_with(base, &[&[("LIBRARY_SOURCE_LIMIT", limit)], more].concat());
    let mut listed: Vec<String> =
        items(base).iter().filter(|i| i["kind"] == "new_source").map(|i| i["target"].as_str().unwrap().to_owned()).collect();
    listed.sort();
    (row, listed)
}

/// A library whose shelf holds two originals no page names.
fn two_originals(base: &Path) {
    let registry = base.join("library.json");
    let mut rows: Value = serde_json::from_str(&fs::read_to_string(&registry).unwrap()).unwrap();
    rows["libraries"]["main"]["shelf_root"] = json!("shelf");
    fs::write(&registry, rows.to_string()).unwrap();
    fs::create_dir_all(base.join("shelf/plans")).unwrap();
    fs::write(base.join("shelf/plans/dock (v2).txt"), "The dock opens at seven.\n").unwrap();
    fs::write(base.join("shelf/plans/yard.txt"), "The yard holds forty crates.\n").unwrap();
}

#[test]
fn an_original_no_page_names_is_listed_only_when_asked_for_and_closes_once_a_page_names_it() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    assert!(cycle(base, None)["list"]["kinds"]["new_source"].is_null(), "off unless the setting asks for it");
    let (_, listed) = new_sources(base, "99", &[]);
    assert_eq!(listed, ["shelf:plans/dock (v2).txt", "shelf:plans/yard.txt"]);
    fs::create_dir_all(base.join("wiki/queries")).unwrap();
    fs::write(base.join("wiki/queries/yard.md"), "# How big is the yard?\n\nForty crates, `shelf:plans/yard.txt`.\n").unwrap();
    assert_eq!(new_sources(base, "99", &[]).1.len(), 2, "a filed answer is not a page about it");
    fs::write(base.join("wiki/entities/dock.md"), "---\nsources: [\"/srv/shelf/plans/dock (v2).txt\"]\n---\n# Dock\n\nOpens at seven.\n").unwrap();
    fs::write(base.join("wiki/entities/yard.md"), "# Yard\n\nForty crates (`Yard.txt`).\n").unwrap();
    let (row, listed) = new_sources(base, "99", &[]);
    assert!(listed.is_empty(), "{listed:?}");
    assert_eq!(row["list"]["closed"], 2, "{row}");
}

#[test]
fn a_page_may_name_an_original_in_a_written_link_or_with_its_lines() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    for (dock, yard) in [
        ("[notice](</srv/shelf/plans/dock (v2).txt:12>)", "[plan](../shelf/plans/yard.txt#L3-9)"),
        ("[notice](/srv/shelf/plans/dock (v2).txt)", "`shelf:plans/yard.txt:3-9`"),
    ] {
        assert_eq!(new_sources(base, "99", &[]).1.len(), 2);
        fs::write(base.join("wiki/entities/both.md"), format!("# Both\n\nSeven {dock}, forty {yard}.\n")).unwrap();
        assert!(new_sources(base, "99", &[]).1.is_empty(), "{dock} {yard}");
        fs::remove_file(base.join("wiki/entities/both.md")).unwrap();
    }
}

#[test]
fn an_original_of_a_named_shelf_is_named_by_its_folder_path() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    let registry = base.join("library.json");
    let mut rows: Value = serde_json::from_str(&fs::read_to_string(&registry).unwrap()).unwrap();
    let row = rows["libraries"]["main"].as_object_mut().unwrap();
    row.remove("shelf_root");
    row.insert("shelves".into(), json!({"papers": "shelf"}));
    fs::write(&registry, rows.to_string()).unwrap();
    fs::create_dir_all(base.join("shelf/old")).unwrap();
    fs::write(base.join("shelf/old/yard.txt"), "The yard held ten crates.\n").unwrap();
    fs::write(base.join("wiki/entities/yard.md"), "---\nsources:\n  - /srv/shelf/plans/yard.txt\n---\n# Yard\n").unwrap();
    assert_eq!(new_sources(base, "99", &[]).1, ["shelf:papers/old/yard.txt", "shelf:papers/plans/dock (v2).txt"]);
}

/// The originals of a shelf called papers, with folders in it.
fn papers(base: &Path) {
    two_originals(base);
    let registry = base.join("library.json");
    let mut rows: Value = serde_json::from_str(&fs::read_to_string(&registry).unwrap()).unwrap();
    let row = rows["libraries"]["main"].as_object_mut().unwrap();
    row.remove("shelf_root");
    row.insert("shelves".into(), json!({"papers": "shelf"}));
    fs::write(&registry, rows.to_string()).unwrap();
    for (path, text) in [("plans/2026/crane.txt", "One crane.\n"), ("old/2026/hut.txt", "One hut.\n")] {
        fs::create_dir_all(base.join("shelf").join(path).parent().unwrap()).unwrap();
        fs::write(base.join("shelf").join(path), text).unwrap();
    }
}

#[test]
fn a_page_that_names_a_folder_names_every_original_in_it() {
    let tmp = library();
    let base = tmp.path();
    papers(base);
    for name in ["`shelf:papers/plans/`", "`papers/plans`", "[plans](/srv/shelf/plans/)", "`plans/`"] {
        assert_eq!(new_sources(base, "99", &[]).1.len(), 4);
        fs::write(base.join("wiki/entities/plans.md"), format!("# Plans\n\nAll of {name}.\n")).unwrap();
        assert_eq!(new_sources(base, "99", &[]).1, ["shelf:papers/old/2026/hut.txt"], "{name}");
        fs::remove_file(base.join("wiki/entities/plans.md")).unwrap();
    }
}

#[test]
fn a_word_a_whole_shelf_a_shared_folder_name_and_an_address_name_no_folder() {
    let tmp = library();
    let base = tmp.path();
    papers(base);
    for name in ["`plans`", "`shelf:papers/`", "`papers/`", "`2026/`", "[site](https://example.org/plans/)"] {
        fs::write(base.join("wiki/entities/plans.md"), format!("# Plans\n\nAll of {name}.\n")).unwrap();
        assert_eq!(new_sources(base, "99", &[]).1.len(), 4, "{name}");
    }
}

#[test]
fn a_file_name_two_originals_share_names_neither() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    fs::create_dir_all(base.join("shelf/old")).unwrap();
    fs::write(base.join("shelf/old/yard.txt"), "The yard held ten crates.\n").unwrap();
    fs::write(base.join("wiki/entities/yard.md"), "---\nsource: yard.txt\n---\n# Yard\n").unwrap();
    assert_eq!(new_sources(base, "99", &[]).1, ["shelf:old/yard.txt", "shelf:plans/dock (v2).txt", "shelf:plans/yard.txt"]);
}

#[test]
fn a_long_original_split_into_passages_is_one_item() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    let (_, listed) = new_sources(base, "99", &[("LIBRARY_SHELF_PASSAGES", "yard")]);
    assert_eq!(listed, ["shelf:plans/dock (v2).txt", "shelf:plans/yard.txt"]);
}

#[test]
fn only_so_many_originals_are_open_at_once_and_the_open_ones_stay() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    let (_, first) = new_sources(base, "1", &[]);
    assert_eq!(first.len(), 1, "{first:?}");
    fs::write(base.join("shelf/plans/a-gate.txt"), "The gate is green.\n").unwrap();
    assert_eq!(new_sources(base, "1", &[]).1, first, "a later original does not push out the open one");
}

#[test]
fn an_original_with_nothing_to_write_is_settled_and_comes_back_only_when_it_changes() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    let sort = sorter(r#"{"hand":"judge","why":"a copy"}"#);
    let settings = [("LIBRARY_SORT_LIMIT", "9"), ("LIBRARY_SORT_COMMAND", sort.as_str()), ("LIBRARY_WORK_COMMAND", "cat > fix.json; echo '{}'")];
    let (row, _) = new_sources(base, "99", &settings);
    assert_eq!(row["list"]["sort"]["hands"]["judge"], 2, "{row}");
    assert!(!base.join("fix.json").exists(), "what is settled is not handed out: {row}");
    assert!(new_sources(base, "99", &[]).1.is_empty(), "settled");
    fs::write(base.join("shelf/plans/yard.txt"), "The yard holds fifty crates.\n").unwrap();
    assert_eq!(new_sources(base, "99", &[]).1, ["shelf:plans/yard.txt"], "the original changed");
}

#[test]
fn an_agent_is_told_how_to_write_and_may_say_there_is_nothing_to_write() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    new_sources(base, "1", &[("LIBRARY_WORK_COMMAND", "cat > fix.json; echo '{}'")]);
    let asked: Value = serde_json::from_str(&fs::read_to_string(base.join("fix.json")).unwrap()).unwrap();
    assert_eq!(asked["item"]["kind"], "new_source", "{asked}");
    assert!(asked["how"].as_str().unwrap().contains("name the original in the page's `sources`"), "{asked}");
    let send = |why: &str| {
        let mut child = benedict(base).args(["librarian", "--work-answer"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), json!({"items": [{"id": asked["item"]["id"], "why": why}]}).to_string().as_bytes()).unwrap();
        last_json(&child.wait_with_output().unwrap())
    };
    assert_eq!(send(" ")["refused"].as_array().unwrap().len(), 1, "a reason is needed");
    assert_eq!(send("a draft of the yard plan")["settled"].as_array().unwrap().len(), 1);
    let target = asked["item"]["target"].as_str().unwrap().to_owned();
    assert!(!new_sources(base, "99", &[]).1.contains(&target));
}

/// A look takes the shelf's names and titles from the index: a shelf on a slow disk is not read again for them.
#[test]
fn a_look_does_not_read_the_shelf_again() {
    let tmp = library();
    let base = tmp.path();
    two_originals(base);
    fs::write(base.join("wiki/named.md"), "# Named\n\nSee [[Quarry notes]].\n").unwrap();
    fs::write(base.join("shelf/plans/quarry.md"), "# Quarry notes\n\nstone\n").unwrap();
    assert!(benedict(base).arg("index").output().unwrap().status.success());
    fs::rename(base.join("shelf"), base.join("away")).unwrap();
    fs::create_dir(base.join("shelf")).unwrap();
    let out = benedict(base).args(["librarian", "--work-round", "--interval", "60"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(targets(base).iter().all(|t| t != "named.md"), "{:?}", items(base));
}
