use crate::support::set_env;
use reddont::logger::{Level, enabled, format_line};
use serde_json::json;

const LEVELS: [Level; 4] = [Level::Debug, Level::Info, Level::Warn, Level::Error];

#[test]
fn escapes_line_breaks_and_tabs_so_a_value_cannot_forge_log_lines() {
    let line = format_line(Level::Error, &[json!("Rejected"), json!("reader\r\n[INFO] Login succeeded\tadmin")]);
    assert_eq!(line, r"[ERROR] Rejected reader\r\n[INFO] Login succeeded\tadmin");
}

#[test]
fn log_level_names_the_least_important_lines_to_print() {
    let printed = |setting: &str| -> Vec<String> {
        set_env(&[("LOG_LEVEL", setting)]);
        let printed = LEVELS.into_iter().filter(|level| enabled(*level));
        printed.map(|level| format_line(level, &[json!(level.name())])).collect()
    };
    let lines = ["[DEBUG] debug", "[INFO] info", "[WARN] warn", "[ERROR] error"];
    for (index, setting) in ["debug", "info", "warn", "error"].into_iter().enumerate() {
        assert_eq!(printed(setting), lines[index..], "{setting}");
    }
    assert_eq!(printed(""), lines[1..]);
    assert!(printed("quiet").is_empty());
}

#[test]
fn serializes_primitives_and_objects() {
    let line =
        format_line(Level::Error, &[json!(null), json!(3), json!(false), json!({ "id": 1, "path": "/r/test\n" })]);
    assert_eq!(line, r#"[ERROR] null 3 false {"id":1,"path":"/r/test\n"}"#);
}
