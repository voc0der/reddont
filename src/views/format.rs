//! How numbers, times and addresses print on pages.
use crate::js::{self, group_digits, iso_time, now_ms, number, show, show_number, to_fixed};
use jiff::tz::TimeZone;
use serde_json::Value;
use url::Url;

fn round(number: f64) -> f64 {
    (number + 0.5).floor()
}

fn count(value: &Value) -> f64 {
    Some(number(value)).filter(|number| number.is_finite()).unwrap_or(0.0)
}

/// 1.3k and 2.2mil; smaller numbers, and none at all, print as they are.
pub fn short_number(value: &Value) -> String {
    let number = number(value);
    if number >= 1e6 {
        format!("{}mil", to_fixed(number / 1e6, 1))
    } else if number >= 1e3 {
        format!("{}k", to_fixed(number / 1e3, 1))
    } else {
        show(value)
    }
}

/// Counts the way reddit prints them on buttons: 953, 1.3K, 12.3K, 2.2M.
pub fn compact_count(value: &Value) -> String {
    let count = count(value);
    if count.abs() < 1000.0 {
        return show_number(count);
    }
    let sign = if count < 0.0 { "-" } else { "" };
    let units = [(1_000, "K"), (1_000_000, "M"), (1_000_000_000, "B"), (1_000_000_000_000, "T")];
    // Whole tenths of each unit, rounded in whole numbers so ties go up.
    let count = count.abs().round() as u128;
    let tenths = |size: u128| (count * 10 + size / 2) / size;
    // 999,950 rounds up to 1M, not 1000K.
    let (size, unit) = units.into_iter().find(|(size, _)| tenths(*size) < 10_000).unwrap_or(units[3]);
    let (whole, tenth) = (tenths(size) / 10, tenths(size) % 10);
    let fraction = if tenth == 0 { String::new() } else { format!(".{tenth}") };
    format!("{sign}{whole}{fraction}{unit}")
}

/// Scores the way old reddit prints them: 8742, 12.4k, 123k.
pub fn score(value: &Value) -> String {
    let score = count(value);
    if score.abs() >= 100_000.0 {
        format!("{}k", show_number(round(score / 1000.0)))
    } else if score.abs() >= 10_000.0 {
        format!("{}k", to_fixed(score / 1000.0, 1))
    } else {
        show_number(score)
    }
}

/// 1,234,567.
pub fn whole_number(value: &Value) -> String {
    group_digits(count(value))
}

pub fn plural(value: &Value, word: &str) -> String {
    format!("{word}{}", if number(value) == 1.0 && !value.is_null() { "" } else { "s" })
}

const MINUTE: f64 = 60.0;
const HOUR: f64 = MINUTE * 60.0;
const DAY: f64 = HOUR * 24.0;
const MONTH: f64 = DAY * 30.0;
const YEAR: f64 = DAY * 365.0;

/// How long ago a time in seconds since 1970 was: 45s, 5m, 3h, 2d, 4mo, 1y.
pub fn short_span(since: f64) -> String {
    let elapsed = now_ms() / 1000.0 - since;
    let (size, unit) = match elapsed {
        elapsed if elapsed < MINUTE => (1.0, "s"),
        elapsed if elapsed < HOUR => (MINUTE, "m"),
        elapsed if elapsed < DAY => (HOUR, "h"),
        elapsed if elapsed < MONTH => (DAY, "d"),
        elapsed if elapsed < YEAR => (MONTH, "mo"),
        _ => (YEAR, "y"),
    };
    format!("{}{unit}", show_number(round(elapsed / size)))
}

fn time(value: &Value) -> Option<f64> {
    Some(number(value)).filter(|time| time.is_finite() && *time != 0.0)
}

pub fn time_ago(created: &Value) -> String {
    match time(created).map(short_span) {
        None => String::new(),
        Some(span) if span.ends_with('s') => "just now".into(),
        Some(span) => format!("{span} ago"),
    }
}

/// Old reddit's long-form spans: "1 minute", "12 hours", "3 years"; None for
/// less than a minute.
fn long_span(seconds: f64) -> Option<String> {
    let units = [("year", YEAR), ("month", MONTH), ("day", DAY), ("hour", HOUR), ("minute", MINUTE)];
    units.into_iter().find_map(|(unit, size)| {
        let count = (seconds / size).floor();
        (count >= 1.0).then(|| format!("{} {unit}{}", show_number(count), if count == 1.0 { "" } else { "s" }))
    })
}

pub fn time_ago_long(created: &Value) -> String {
    let Some(created) = time(created) else { return String::new() };
    match long_span(now_ms() / 1000.0 - created) {
        Some(span) => format!("{span} ago"),
        None => "just now".into(),
    }
}

/// A community's age.
pub fn age(created: &Value) -> String {
    long_span(now_ms() / 1000.0 - number(created)).unwrap_or_else(|| "less than a day".into())
}

pub fn iso(created: &Value) -> String {
    time(created).and_then(js::date).map(iso_time).unwrap_or_default()
}

pub fn utc(created: &Value) -> String {
    time(created).and_then(js::date).map(js::utc_time).unwrap_or_default()
}

/// "02 Oct 2026", as old reddit's sidebar prints submission dates.
pub fn day(created: &Value) -> String {
    js::date(number(created)).map(|date| date.strftime("%d %b %Y").to_string()).unwrap_or_default()
}

/// "Oct 2, 2026", in the server's time zone.
pub fn local_day(created: &Value) -> String {
    let date = js::date(number(created)).map(|date| date.to_zoned_datetime(TimeZone::system()));
    date.map(|date| date.strftime("%b %-d, %Y").to_string()).unwrap_or_default()
}

/// Undoes the escaping of Reddit's JSON text.
pub fn decode_entities(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// A color such as "#ff4500", which can go in a style as it is.
pub fn safe_color(value: &Value) -> Option<&str> {
    let color = value.as_str()?;
    let digits = color.strip_prefix('#')?;
    ((3..=8).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_hexdigit())).then_some(color)
}

/// A post's own link, as Reddit sent it, when it's an http or https URL. Any
/// other scheme, such as javascript:, would run on this site when clicked, so
/// the link gets no href. Browsers parse the URL as Url::parse does.
pub fn safe_external_url(url: &Value) -> Option<&str> {
    let url = url.as_str()?;
    matches!(Url::parse(url).ok()?.scheme(), "http" | "https").then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn counts_round_the_way_reddit_prints_them() {
        for (count, printed) in [
            (0, "0"),
            (953, "953"),
            (1000, "1K"),
            (1250, "1.3K"),
            (12345, "12.3K"),
            (999_949, "999.9K"),
            (999_950, "1M"),
            (2_150_000, "2.2M"),
            (-1250, "-1.3K"),
        ] {
            assert_eq!(compact_count(&json!(count)), printed, "{count}");
        }
        assert_eq!(compact_count(&Value::Null), "0");
    }

    #[test]
    fn scores_shorten_from_ten_thousand() {
        for (count, printed) in [(8742, "8742"), (12_449, "12.4k"), (99_999, "100.0k"), (123_456, "123k"), (-5, "-5")] {
            assert_eq!(score(&json!(count)), printed, "{count}");
        }
    }

    #[test]
    fn links_that_run_script_get_no_address() {
        assert_eq!(safe_external_url(&json!("https://example.com/a")), Some("https://example.com/a"));
        for url in ["javascript:alert(1)", " javascript:alert(1)", "java\nscript:alert(1)", "data:text/html,x", "/r/x"]
        {
            assert_eq!(safe_external_url(&json!(url)), None, "{url}");
        }
    }

    #[test]
    fn feed_counts_shorten_from_a_thousand() {
        for (count, printed) in [(999, "999"), (1250, "1.3k"), (2_200_000, "2.2mil")] {
            assert_eq!(short_number(&json!(count)), printed);
        }
        assert_eq!(compact_count(&json!(2.5e15)), "2500T");
    }

    #[test]
    fn times_print_as_how_long_ago_they_were() {
        let ago = |seconds: f64| json!(now_ms() / 1000.0 - seconds);
        for (seconds, short, long) in [
            (20.0, "just now", "just now"),
            (5.0 * MINUTE, "5m ago", "5 minutes ago"),
            (HOUR, "1h ago", "1 hour ago"),
            (3.0 * DAY, "3d ago", "3 days ago"),
            (2.0 * MONTH, "2mo ago", "2 months ago"),
            (3.0 * YEAR, "3y ago", "3 years ago"),
        ] {
            assert_eq!(time_ago(&ago(seconds)), short);
            assert_eq!(time_ago_long(&ago(seconds)), long);
        }
        assert_eq!(age(&ago(30.0)), "less than a day");
        assert_eq!((time_ago(&Value::Null), time_ago_long(&Value::Null)), (String::new(), String::new()));
    }

    #[test]
    fn local_days_follow_the_servers_clock() {
        let noon = jiff::civil::date(2026, 10, 2).at(12, 0, 0, 0).to_zoned_datetime(TimeZone::system()).unwrap();
        assert_eq!(local_day(&json!(noon.timestamp().as_second())), "Oct 2, 2026");
        assert_eq!(local_day(&json!("unknown")), "");
    }
}
