//! What the tests share.
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// A folder of the test's own, removed when this goes.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        static LAST: AtomicU32 = AtomicU32::new(0);
        let number = LAST.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("reddont-{name}-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&path).expect("the temporary folder is writable");
        TempDir(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn write(&self, name: &str, contents: &str) -> PathBuf {
        let file = self.0.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, contents).unwrap();
        file
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

thread_local! {
    static UPSTREAM: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Makes these the only settings, for this test alone. Its stand-in for the
/// internet stays.
pub fn set_env(settings: &[(&str, &str)]) {
    let settings = settings.iter().map(|(name, value)| (name.to_string(), value.to_string()));
    let upstream = UPSTREAM.with_borrow(Clone::clone).map(|url| ("REDDONT_TEST_UPSTREAM".to_string(), url));
    reddont::env::replace(settings.chain(upstream).collect());
}

/// Sends what this test asks the internet to `url`, and clears its settings.
pub fn set_upstream(url: &str) {
    UPSTREAM.set(Some(url.into()));
    set_env(&[]);
}

/// What was logged at this level since the last call, keeping it from the
/// test's output. Call it once before anything logs.
pub fn logged(level: &str) -> Vec<Value> {
    reddont::test_hooks::capture_logs();
    let lines = reddont::test_hooks::take_logs().into_iter();
    lines.filter(|line| line["level"] == level).map(|mut line| line["args"].take()).collect()
}

/// A query string's names and values.
pub fn pairs(query: &str) -> BTreeMap<String, String> {
    form_urlencoded::parse(query.as_bytes()).into_owned().collect()
}

pub fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

#[track_caller]
pub fn assert_has(text: &str, part: &str) {
    assert!(text.contains(part), "{part:?} is not in:\n{text}");
}

#[track_caller]
pub fn assert_lacks(text: &str, part: &str) {
    assert!(!text.contains(part), "{part:?} is in:\n{text}");
}

#[track_caller]
pub fn assert_matches(text: &str, pattern: &str) {
    assert!(regex::Regex::new(pattern).unwrap().is_match(text), "{text:?} does not match {pattern}");
}

/// A throwaway TLS certificate for 127.0.0.1 and its key, in PEM.
pub fn certificate() -> (String, String) {
    let made = rcgen::generate_simple_self_signed(["127.0.0.1".to_string()]).unwrap();
    (made.cert.pem(), made.signing_key.serialize_pem())
}

/// What each match of the pattern's first group holds.
pub fn captures(text: &str, pattern: &str) -> Vec<String> {
    regex::Regex::new(pattern).unwrap().captures_iter(text).map(|found| found[1].to_string()).collect()
}

#[track_caller]
pub fn capture(text: &str, pattern: &str) -> String {
    let found = captures(text, pattern).into_iter().next();
    found.unwrap_or_else(|| panic!("nothing matches {pattern} in:\n{text}"))
}

#[track_caller]
pub fn assert_no_match(text: &str, pattern: &str) {
    let found = regex::Regex::new(pattern).unwrap().find(text).map(|found| found.as_str().to_string());
    assert_eq!(found, None, "{pattern}");
}

/// One JSON object with another's fields put over its own.
pub fn merge(mut base: Value, changes: Value) -> Value {
    base.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
    base
}

/// Seconds since 1970.
pub fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}
