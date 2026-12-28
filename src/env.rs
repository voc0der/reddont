//! Settings, all of which come from environment variables.

/// The value of a setting, if it's set. An empty value counts as set.
pub fn var(name: &str) -> Option<String> {
    #[cfg(feature = "test-hooks")]
    if let Some(value) = REPLACED.with_borrow(|all| all.as_ref().map(|settings| settings.get(name).cloned())) {
        return value;
    }
    std::env::var(name).ok()
}

/// The value of a setting that isn't empty.
pub fn non_empty(name: &str) -> Option<String> {
    var(name).filter(|value| !value.is_empty())
}

/// The trimmed value of a setting that isn't blank.
pub fn trimmed(name: &str) -> Option<String> {
    var(name).map(|value| value.trim().to_string()).filter(|value| !value.is_empty())
}

/// `true` or `1`, in any case.
pub fn is_true(value: &str) -> bool {
    value == "1" || value.eq_ignore_ascii_case("true")
}

/// The items of a comma-separated list, trimmed, without blanks.
pub fn split_csv(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|item| !item.is_empty()).map(String::from).collect()
}

#[cfg(feature = "test-hooks")]
type Settings = std::collections::HashMap<String, String>;

#[cfg(feature = "test-hooks")]
thread_local! {
    static REPLACED: std::cell::RefCell<Option<Settings>> = const { std::cell::RefCell::new(None) };
}

/// Replaces the whole environment on this thread, so that tests with settings
/// of their own can run side by side.
#[cfg(feature = "test-hooks")]
pub fn replace(settings: Settings) {
    REPLACED.set(Some(settings));
}
