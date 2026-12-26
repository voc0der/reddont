//! Calls reddont's functions from the JavaScript test suite, which passes and
//! gets JSON. tests/bridge/index.js is the other side.
//!
//! A call says what the environment holds, so tests can change settings as
//! they go. Functions that wait for something run in the background, and the
//! suite asks for their result until it's there; meanwhile it answers their
//! requests to the internet itself.
mod calls;
mod media;
mod render;

use serde_json::{Value, json};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use tokio::runtime::Runtime;

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| Runtime::new().expect("threads can start"));
static RESULTS: LazyLock<Mutex<HashMap<u64, Value>>> = LazyLock::new(Default::default);
static LAST_CALL: AtomicU64 = AtomicU64::new(0);

/// `{ "value" }`, or `{ "error" }` with what the function refused.
type Outcome = Result<Value, String>;

fn outcome_json(outcome: std::thread::Result<Outcome>) -> Value {
    match outcome {
        Ok(Ok(value)) => json!({ "value": value }),
        Ok(Err(error)) => json!({ "error": error }),
        Err(panic) => {
            let text = panic.downcast_ref::<String>().cloned();
            let text = text.or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()));
            json!({ "error": format!("panicked: {}", text.unwrap_or_default()) })
        }
    }
}

fn respond(mut answer: Value) -> *mut c_char {
    answer["logs"] = reddont::test_hooks::take_logs().into();
    CString::new(answer.to_string()).expect("JSON escapes NUL").into_raw()
}

/// Calls a function: `{ "name", "args", "env" }`.
///
/// # Safety
/// `request` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reddont_call(request: *const c_char) -> *mut c_char {
    let request: Value =
        serde_json::from_slice(unsafe { CStr::from_ptr(request) }.to_bytes()).expect("the call is JSON");
    reddont::test_hooks::capture_logs();
    let settings = request["env"].as_object().into_iter().flatten();
    if let Some(now) = request["now"].as_f64() {
        reddont::test_hooks::set_clock(now);
    }
    reddont::env::replace(
        settings.filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string()))).collect(),
    );
    let name = request["name"].as_str().unwrap_or_default().to_string();
    let args = request["args"].clone();
    let _runtime = RUNTIME.enter();
    if let Some(work) = calls::start(&name, &args) {
        let id = LAST_CALL.fetch_add(1, Ordering::Relaxed) + 1;
        RUNTIME.spawn(async move {
            let outcome = tokio::spawn(work).await.map_err(|error| error.into_panic());
            RESULTS.lock().unwrap().insert(id, outcome_json(outcome));
        });
        return respond(json!({ "pending": id }));
    }
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| calls::call(&name, &args)));
    respond(outcome_json(outcome))
}

/// A background call's result, or `{ "pending" }`.
#[unsafe(no_mangle)]
pub extern "C" fn reddont_result(id: u64) -> *mut c_char {
    let result = RESULTS.lock().unwrap().remove(&id);
    respond(result.unwrap_or_else(|| json!({ "pending": id })))
}

/// # Safety
/// `answer` came from this library, and is freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reddont_free(answer: *mut c_char) {
    drop(unsafe { CString::from_raw(answer) });
}

/// Writes what a coverage run has counted so far.
#[unsafe(no_mangle)]
pub extern "C" fn reddont_save_coverage() {
    #[cfg(coverage)]
    {
        unsafe extern "C" {
            fn __llvm_profile_write_file() -> std::ffi::c_int;
        }
        unsafe { __llvm_profile_write_file() };
    }
}
