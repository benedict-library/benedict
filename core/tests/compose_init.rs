//! A library container stops when it is told to: benedict runs as process 1 and ignores SIGTERM, so every service
//! built from the library image runs under an init that passes the signal on.
#[test]
fn every_library_service_runs_under_an_init() {
    let compose = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../compose.yaml")).unwrap();
    let runtime: Vec<&str> = compose.split("x-runtime:").nth(1).unwrap().lines().skip(1).take_while(|l| l.starts_with("  ")).collect();
    assert!(runtime.iter().any(|l| l.trim() == "init: true"), "x-runtime needs init: true: {runtime:?}");
    for service in ["library", "room", "librarian"] {
        let block: Vec<&str> = compose.split(&format!("\n  {service}:\n")).nth(1).unwrap().lines().take_while(|l| l.starts_with("    ")).collect();
        assert!(block.iter().any(|l| l.trim() == "<<: *runtime"), "{service} takes the runtime (and its init): {block:?}");
    }
}
