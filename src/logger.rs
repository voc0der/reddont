//! One line per event, on standard output for debug and info and on standard
//! error for warnings and errors. Control characters are escaped, so what a
//! request contains can't start a line of its own.
use crate::env;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }
}

/// LOG_LEVEL's level. A name that isn't a level logs nothing.
fn threshold() -> Option<Level> {
    match env::non_empty("LOG_LEVEL").as_deref() {
        None | Some("info") => Some(Level::Info),
        Some("debug") => Some(Level::Debug),
        Some("warn") => Some(Level::Warn),
        Some("error") => Some(Level::Error),
        Some(_) => None,
    }
}

pub fn enabled(level: Level) -> bool {
    threshold().is_some_and(|threshold| level >= threshold)
}

fn escape_control(text: &str) -> String {
    text.replace('\r', "\\r").replace('\n', "\\n").replace('\t', "\\t")
}

pub fn format_line(level: Level, args: &[Value]) -> String {
    let parts: Vec<String> = args
        .iter()
        .map(|arg| match arg {
            Value::String(text) => escape_control(text),
            other => escape_control(&other.to_string()),
        })
        .collect();
    format!("[{}] {}", level.name().to_uppercase(), parts.join(" "))
}

pub fn write(level: Level, args: Vec<Value>) {
    #[cfg(feature = "test-hooks")]
    if crate::test_hooks::capture_log(level, &args) {
        return;
    }
    if !enabled(level) {
        return;
    }
    let line = format_line(level, &args);
    if level >= Level::Warn { eprintln!("{line}") } else { println!("{line}") }
}

/// An error as a log argument.
pub fn error_value(error: &dyn std::fmt::Display) -> Value {
    json!({ "name": "Error", "message": error.to_string() })
}

/// `debug!("message", value, ...)`: each value is anything `json!` takes.
#[macro_export]
macro_rules! debug {
    ($($arg:expr),+ $(,)?) => {
        $crate::logger::write($crate::logger::Level::Debug, vec![$(serde_json::json!($arg)),+])
    };
}
#[macro_export]
macro_rules! info {
    ($($arg:expr),+ $(,)?) => {
        $crate::logger::write($crate::logger::Level::Info, vec![$(serde_json::json!($arg)),+])
    };
}
#[macro_export]
macro_rules! warn {
    ($($arg:expr),+ $(,)?) => {
        $crate::logger::write($crate::logger::Level::Warn, vec![$(serde_json::json!($arg)),+])
    };
}
#[macro_export]
macro_rules! error {
    ($($arg:expr),+ $(,)?) => {
        $crate::logger::write($crate::logger::Level::Error, vec![$(serde_json::json!($arg)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_cannot_start_a_line_of_its_own() {
        let line = format_line(Level::Warn, &[json!("a\r\n[ERROR] b\tc"), json!({ "path": "/x\ny" })]);
        assert_eq!(line, "[WARN] a\\r\\n[ERROR] b\\tc {\"path\":\"/x\\ny\"}");
    }
}
