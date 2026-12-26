//! Post search options, as old reddit's search forms and result menus offer
//! them: a sort, a time range, NSFW results, and an optional subreddit that
//! the search can be limited to.
use super::{first_text, is_community_name};
use crate::js::{encode_form, parse_int};
use crate::params::Params;
use serde_json::Value;

pub const SEARCH_SORTS: [&str; 5] = ["relevance", "hot", "top", "new", "comments"];
pub const SEARCH_TIMES: [&str; 6] = ["hour", "day", "week", "month", "year", "all"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Search {
    pub q: String,
    pub sort: String,
    pub t: String,
    pub subreddit: String,
    pub restrict: bool,
    pub nsfw: bool,
    pub after: String,
    pub count: i64,
}

fn is_post_cursor(text: &str) -> bool {
    text.strip_prefix("t3_")
        .is_some_and(|id| (1..=16).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn without_community_prefix(text: &str) -> &str {
    let bare = text.strip_prefix('/').unwrap_or(text);
    match bare.get(..2) {
        Some(prefix) if prefix.eq_ignore_ascii_case("r/") => &bare[2..],
        _ => text,
    }
}

pub fn parse_search_query(query: &Value) -> Search {
    let value = |name| first_text(query, name).unwrap_or("").trim();
    let listed = |name, allowed: &[&str], fallback: &str| {
        let value = value(name);
        if allowed.contains(&value) { value } else { fallback }.to_string()
    };
    let subreddit = Some(without_community_prefix(value("sr"))).filter(|name| is_community_name(name)).unwrap_or("");
    let after = Some(value("after")).filter(|after| is_post_cursor(after)).unwrap_or("");
    Search {
        q: value("q").to_string(),
        sort: listed("sort", &SEARCH_SORTS, "relevance"),
        t: listed("t", &SEARCH_TIMES, "all"),
        subreddit: subreddit.to_string(),
        restrict: !subreddit.is_empty() && value("restrict_sr") == "on",
        nsfw: value("include_over_18") == "on",
        after: after.to_string(),
        count: if after.is_empty() { 0 } else { parse_int(value("count")).unwrap_or(0).max(0) },
    }
}

/// Parameters for reddit's search.json. The NSFW choice is always explicit,
/// so an unchecked box excludes adult results whatever the account default.
pub fn search_request_options(search: &Search) -> Params {
    let mut options = Params::new()
        .with("sort", &search.sort)
        .with("t", &search.t)
        .with("include_over_18", if search.nsfw { "on" } else { "off" });
    if search.restrict {
        options.set("restrict_sr", "on");
        options.set("type", "link");
    }
    if !search.after.is_empty() {
        options.set("after", &search.after);
        options.set("count", search.count.to_string());
    }
    options
}

/// A results URL for a search. Changing the sort, time, or scope starts again
/// from the first page, so callers clear `after` and `count` with `first_page`.
pub fn search_href(search: &Search, view: &str) -> String {
    let mut params = vec![("q", search.q.clone())];
    if !search.subreddit.is_empty() {
        params.push(("sr", search.subreddit.clone()));
        if search.restrict {
            params.push(("restrict_sr", "on".into()));
        }
    }
    if search.nsfw {
        params.push(("include_over_18", "on".into()));
    }
    params.push(("sort", search.sort.clone()));
    params.push(("t", search.t.clone()));
    if !search.after.is_empty() {
        params.push(("after", search.after.clone()));
        params.push(("count", search.count.to_string()));
    }
    params.push(("view", if view == "card" { "card" } else { "compact" }.into()));
    format!("/post-search?{}", encode_form(params))
}

impl Search {
    pub fn first_page(&self) -> Search {
        Search { after: String::new(), count: 0, ..self.clone() }
    }
}
