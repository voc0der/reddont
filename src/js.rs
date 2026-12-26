//! Reddit's JSON is loosely typed: a field can be missing, null, or a number
//! where another listing has a string. These helpers read `Value`s with the
//! forgiving rules the pages were written for: a missing field reads as null,
//! and null prints as nothing.
use jiff::Timestamp;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde_json::{Number, Value};

pub static NULL: Value = Value::Null;

pub trait Json {
    /// The field, or null.
    fn at(&self, key: &str) -> &Value;
    /// The field as text when it is a string that isn't empty.
    fn text(&self, key: &str) -> Option<&str>;
    /// The field's items, or none.
    fn items(&self, key: &str) -> &[Value];
    /// Whether the field is there at all, null included.
    fn has(&self, key: &str) -> bool;
    /// Whether the field is true, a number other than 0, or text, a list or an
    /// object.
    fn is(&self, key: &str) -> bool;
}

impl Json for Value {
    fn at(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&NULL)
    }
    fn text(&self, key: &str) -> Option<&str> {
        self.at(key).as_str().filter(|text| !text.is_empty())
    }
    fn items(&self, key: &str) -> &[Value] {
        self.at(key).as_array().map_or(&[], Vec::as_slice)
    }
    fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
    fn is(&self, key: &str) -> bool {
        truthy(self.at(key))
    }
}

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(on) => *on,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0 && !number.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Text's length as browsers count it for maxlength, in UTF-16 units.
pub fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// How a value prints in a page; null prints as nothing.
pub fn show(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(on) => on.to_string(),
        Value::Number(number) => number.as_f64().map(show_number).unwrap_or_default(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(show).collect::<Vec<_>>().join(","),
        Value::Object(_) => value.to_string(),
    }
}

/// The shortest text that reads back as the same number, without ".0".
pub fn show_number(number: f64) -> String {
    ryu_js::Buffer::new().format(number).to_string()
}

pub fn number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(on) => f64::from(u8::from(*on)),
        Value::Number(number) => number.as_f64().unwrap_or(f64::NAN),
        Value::String(text) => parse_number(text),
        Value::Array(_) | Value::Object(_) => f64::NAN,
    }
}

/// A whole text as a decimal number; blank text is 0 and anything else NaN.
pub fn parse_number(text: &str) -> f64 {
    let text = text.trim();
    if text.is_empty() {
        return 0.0;
    }
    if text.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
        && text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
    {
        return text.parse().unwrap_or(f64::NAN);
    }
    f64::NAN
}

/// The whole number text starts with, ignoring what follows it.
pub fn parse_int(text: &str) -> Option<i64> {
    let text = text.trim_start();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let end = digits.bytes().position(|b| !b.is_ascii_digit()).unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let number = digits[..end].parse::<i64>().unwrap_or(i64::MAX);
    Some(if negative { -number } else { number })
}

/// How deeply JSON may nest. Each reply to a comment is five levels deeper, and
/// serde_json's own limit, 128, would refuse a thread 25 replies deep.
const MAX_JSON_DEPTH: usize = 1000;

/// The stack each of the server's threads gets: enough to read, change and draw
/// JSON as deep as that.
pub const THREAD_STACK: usize = 32 << 20;

fn is_too_deep(text: &[u8]) -> bool {
    let (mut depth, mut in_string, mut is_escaped) = (0usize, false, false);
    text.iter().any(|byte| {
        match byte {
            _ if is_escaped => is_escaped = false,
            b'\\' if in_string => is_escaped = true,
            b'"' => in_string = !in_string,
            b'[' | b'{' if !in_string => depth += 1,
            b']' | b'}' if !in_string => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth > MAX_JSON_DEPTH
    })
}

/// Reads JSON, with whole numbers written as `1.0` read as `1`, so that they
/// print and pass on without the fraction.
pub fn parse_json(text: &[u8]) -> Option<Value> {
    if is_too_deep(text) {
        return None;
    }
    let mut reader = serde_json::Deserializer::from_slice(text);
    reader.disable_recursion_limit();
    let mut values = reader.into_iter::<Value>();
    let mut value = values.next()?.ok()?;
    if values.next().is_some() {
        return None;
    }
    whole_numbers(&mut value);
    Some(value)
}

fn whole_numbers(value: &mut Value) {
    match value {
        Value::Number(number) if number.is_f64() => {
            let float = number.as_f64().unwrap_or(0.0);
            if float.fract() == 0.0 && float.abs() < 9_007_199_254_740_992.0 {
                *number = Number::from(float as i64);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(whole_numbers),
        Value::Object(fields) => fields.values_mut().for_each(whole_numbers),
        _ => {}
    }
}

/// `number` with `digits` decimals, exact ties rounded up.
pub fn to_fixed(number: f64, digits: usize) -> String {
    // A double has at most 1,074 fraction digits, but one of at least a
    // thousandth, as every number here is, has no more than 62.
    let exact = format!("{:.70}", number.abs());
    let point = exact.find('.').unwrap_or(exact.len());
    let rest = exact[point + 1 + digits..].trim_end_matches('0');
    if rest != "5" {
        return format!("{number:.digits$}");
    }
    let kept: String = exact[..point + 1 + digits].chars().filter(char::is_ascii_digit).collect();
    let mut up = (kept.parse::<u128>().unwrap_or(0) + 1).to_string();
    while up.len() <= digits {
        up.insert(0, '0');
    }
    if digits > 0 {
        up.insert(up.len() - digits, '.');
    }
    if number < 0.0 { format!("-{up}") } else { up }
}

/// 1234567 as "1,234,567".
pub fn group_digits(number: f64) -> String {
    let rounded = (number.abs() * 1000.0).round() / 1000.0;
    let text = show_number(rounded);
    let (whole, fraction) = text.split_once('.').map_or((text.as_str(), None), |(w, f)| (w, Some(f)));
    let mut out = String::new();
    if number < 0.0 && rounded != 0.0 {
        out.push('-');
    }
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if let Some(fraction) = fraction {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub fn encode_component(text: &str) -> String {
    utf8_percent_encode(text, COMPONENT).to_string()
}

/// None for a stray "%" or bytes that aren't UTF-8.
pub fn decode_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for (index, _) in text.match_indices('%') {
        let digits = bytes.get(index + 1..index + 3)?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
    }
    percent_decode_str(text).decode_utf8().ok().map(|text| text.into_owned())
}

/// Query parameters in order, as `a=1&b=2`.
pub fn encode_form<K: AsRef<str>, V: AsRef<str>>(pairs: impl IntoIterator<Item = (K, V)>) -> String {
    form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
}

pub fn now_ms() -> f64 {
    let now = Timestamp::now().as_microsecond() as f64 / 1000.0;
    #[cfg(feature = "test-hooks")]
    let now = crate::test_hooks::now(now);
    now
}

pub fn now_seconds() -> i64 {
    (now_ms() / 1000.0) as i64
}

/// Earlier years print with a sign, which feeds and pages can't hold.
const YEAR_ZERO: Timestamp = Timestamp::constant(-62_167_219_200, 0);

/// The moment `seconds` after 1970, or None when no calendar reaches it.
pub fn date(seconds: f64) -> Option<Timestamp> {
    if !seconds.is_finite() {
        return None;
    }
    let date = Timestamp::from_millisecond((seconds * 1000.0) as i64).ok()?;
    (date >= YEAR_ZERO).then_some(date)
}

pub fn iso_time(date: Timestamp) -> String {
    date.strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string()
}

pub fn utc_time(date: Timestamp) -> String {
    date.strftime("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_nests_only_so_deep() {
        let nested = |depth: usize| format!("{}\"]\\\"[\"{}", "[".repeat(depth), "]".repeat(depth));
        let reads = move |depth| parse_json(nested(depth).as_bytes()).is_some();
        let read = std::thread::Builder::new().stack_size(THREAD_STACK).spawn(move || (reads(1000), reads(1001)));
        assert_eq!(read.unwrap().join().unwrap(), (true, false));
        assert_eq!(parse_json(b"[1.0] 2"), None);
    }

    #[test]
    fn exact_ties_round_up() {
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(1.15, 1), "1.1"); // stored as 1.149999...
        assert_eq!(to_fixed(0.05, 1), "0.1"); // stored as 0.05000...3
        assert_eq!(to_fixed(-12.25, 1), "-12.3");
        assert_eq!(to_fixed(2.0, 4), "2.0000");
        assert_eq!(to_fixed(0.5, 0), "1");
    }

    #[test]
    fn numbers_print_without_a_needless_fraction() {
        assert_eq!(parse_json(b"[1793727383.0, 0.5, 1e3]").unwrap().to_string(), "[1793727383,0.5,1000]");
        assert_eq!(show(&json!(0.97)), "0.97");
        assert_eq!(group_digits(1_234_567.0), "1,234,567");
        assert_eq!(group_digits(-999.0), "-999");
    }

    #[test]
    fn whole_numbers_are_read_from_the_start_of_text() {
        assert_eq!(parse_int(" 25abc"), Some(25));
        assert_eq!(parse_int("-3"), Some(-3));
        assert_eq!(parse_int("abc"), None);
        assert!(parse_number("12px").is_nan());
        assert_eq!(parse_number(""), 0.0);
    }

    #[test]
    fn components_with_stray_percent_signs_are_refused() {
        assert_eq!(decode_component("a%20b").as_deref(), Some("a b"));
        assert_eq!(decode_component("100%"), None);
        assert_eq!(decode_component("%ff"), None);
        assert_eq!(encode_component("a b&c/d"), "a%20b%26c%2Fd");
    }

    #[test]
    fn values_print_and_count_the_way_scripts_have_them() {
        for (value, text, count) in [
            (json!(null), "", 0.0),
            (json!(true), "true", 1.0),
            (json!(1.50), "1.5", 1.5),
            (json!(" 12 "), " 12 ", 12.0),
            (json!(["a", 2]), "a,2", f64::NAN),
            (json!({ "a": 1 }), "{\"a\":1}", f64::NAN),
        ] {
            assert_eq!(show(&value), text);
            assert_eq!(number(&value).to_bits(), count.to_bits(), "{value}");
        }
    }

    #[test]
    fn digits_are_grouped_and_rounded() {
        assert_eq!(group_digits(1234567.0), "1,234,567");
        assert_eq!(group_digits(-1234.5678), "-1,234.568");
        assert_eq!(to_fixed(0.05, 1), "0.1");
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(-0.25, 1), "-0.3");
    }

    #[test]
    fn a_stray_percent_sign_decodes_to_nothing() {
        assert_eq!(decode_component("caf%C3%A9").as_deref(), Some("café"));
        for text in ["100%", "%zz", "%C3"] {
            assert_eq!(decode_component(text), None, "{text}");
        }
    }

    #[test]
    fn a_time_beyond_the_calendar_is_no_date() {
        assert!(date(0.0).is_some());
        for seconds in [f64::NAN, f64::INFINITY, 1e15] {
            assert_eq!(date(seconds), None);
        }
    }
}
