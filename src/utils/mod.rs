pub mod assets;
pub mod page_messages;
pub mod reddit_comments;
pub mod reddit_feed;
pub mod reddit_html;
pub mod reddit_links;
pub mod reddit_listing;
pub mod reddit_page;
pub mod reddit_search;
pub mod safe_redirect;

use serde_json::Value;

/// A parameter's value, the first one when it's given more than once.
pub fn first_text<'a>(query: &'a Value, name: &str) -> Option<&'a str> {
    match query.get(name)? {
        Value::Array(values) => values.first()?.as_str(),
        value => value.as_str(),
    }
}

pub fn is_word(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A community's name: up to 21 letters, digits and underscores.
pub fn is_community_name(text: &str) -> bool {
    text.len() <= 21 && is_word(text)
}

/// Lowercase letters and digits, as in Reddit's IDs.
pub fn is_base36(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Whether text is a fullname of one of these kinds, such as "t3_abc123".
pub fn is_fullname(text: &str, kinds: &[&str]) -> bool {
    text.split_once('_').is_some_and(|(kind, id)| kinds.contains(&kind) && is_base36(id))
}

/// "r/a + b" as "a+b": the usable names of a multireddit, or "" without any.
pub fn sanitize_subreddit_path(value: &str) -> String {
    let names: Vec<&str> = value
        .split('+')
        .map(|part| {
            let part = part.trim();
            match part.get(..2) {
                Some(prefix) if prefix.eq_ignore_ascii_case("r/") => &part[2..],
                _ => part,
            }
        })
        .filter(|part| is_community_name(part))
        .collect();
    names.join("+")
}
