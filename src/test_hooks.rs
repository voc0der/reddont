//! Where the test suite reaches into reddont: it stands in for Reddit, for the
//! sender's address, and for the clock. Built only with the `test-hooks`
//! feature, so a release has none of it.
use crate::env;
use crate::logger::Level;
use crate::upstream::Request;
use axum::body::Body;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

thread_local! {
    static LOGS: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
    static CLOCK_OFFSET: Cell<f64> = const { Cell::new(0.0) };
}

/// Keeps this thread's log lines for take_logs() instead of printing them.
pub fn capture_logs() {
    LOGS.with_borrow_mut(|logs| {
        logs.get_or_insert_default();
    });
}

pub fn take_logs() -> Vec<Value> {
    LOGS.with_borrow_mut(|logs| logs.as_mut().map(std::mem::take)).unwrap_or_default()
}

/// Whether the line was kept.
pub fn capture_log(level: Level, args: &[Value]) -> bool {
    let line = json!({ "level": level.name(), "args": args });
    LOGS.with_borrow_mut(|logs| logs.as_mut().map(|logs| logs.push(line))).is_some()
}

/// Sends every request to the test's stand-in for the internet, which is told
/// what the request was. Without one, requests fail: port 0 takes none.
pub fn redirect_upstream(request: Request) -> Request {
    let url = env::var("REDDONT_TEST_UPSTREAM").unwrap_or_else(|| "http://127.0.0.1:0/".into());
    let description = request.describe().to_string();
    request.sent_to(&url, description)
}

/// The address a test says its request came from.
pub fn peer(request: &axum::http::Request<Body>) -> Option<String> {
    request.headers().get("x-test-peer")?.to_str().ok().map(String::from)
}

/// Moves this thread's clock on by some milliseconds.
pub fn move_clock(milliseconds: f64) {
    CLOCK_OFFSET.set(CLOCK_OFFSET.get() + milliseconds);
}

/// What the clock says when it is really `now`: always REDDONT_TEST_CLOCK's
/// time, if that's set, as in screenshots.
pub fn now(now: f64) -> f64 {
    let fixed = env::var("REDDONT_TEST_CLOCK").and_then(|time| time.parse().ok());
    fixed.unwrap_or_else(|| now + CLOCK_OFFSET.get())
}

/// "interval,rate-limited" in milliseconds.
pub fn cleanup_timing() -> Option<(Duration, Duration)> {
    let timing = env::var("REDDONT_TEST_CLEANUP_TIMING")?;
    let (interval, rate_limited) = timing.split_once(',')?;
    let milliseconds = |text: &str| text.parse().ok().map(Duration::from_millis);
    Some((milliseconds(interval)?, milliseconds(rate_limited)?))
}

/// The folder that stands in for a container's /data.
pub fn data_volume() -> Option<PathBuf> {
    env::var("REDDONT_TEST_DATA_VOLUME").map(PathBuf::from)
}

/// Waits while the test keeps a "<operation>.pause" file in the data folder,
/// and says so with a "<operation>.waiting" one. True when it waited.
async fn wait_at_gate(operation: &str) -> bool {
    let Some(data_dir) = env::non_empty("REDDONT_DATA_DIR") else { return false };
    let file = |state: &str| Path::new(&data_dir).join(format!("{operation}.{state}"));
    if !file("pause").exists() {
        return false;
    }
    std::fs::write(file("waiting"), "Paused").expect("the data folder is the test's own");
    while file("pause").exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    true
}

pub async fn before_password_work() {
    wait_at_gate("password").await;
}

/// True when the test held the refresh, which then fails.
pub async fn holds_token_refresh() -> bool {
    wait_at_gate("refresh").await
}
