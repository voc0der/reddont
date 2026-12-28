use crate::support::{map, pairs};
use reddont::utils::reddit_search::{Search, parse_search_query, search_href, search_request_options};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Everything a search holds, to compare at once.
fn fields(query: Value) -> Value {
    let search = parse_search_query(&query);
    json!([search.q, search.sort, search.t, search.subreddit, search.restrict, search.nsfw, search.after, search.count])
}

fn options(query: Value) -> BTreeMap<String, String> {
    pairs(&search_request_options(&parse_search_query(&query)).encode())
}

#[test]
fn defaults_to_relevance_over_all_time_without_nsfw() {
    let expected = json!(["dgx spark", "relevance", "all", "", false, false, "", 0]);
    assert_eq!(fields(json!({ "q": " dgx spark " })), expected);
}

#[test]
fn keeps_supported_options_and_drops_the_rest() {
    let supported = json!({
        "q": "x", "sort": "comments", "t": "week", "sr": "r/LocalLLaMA", "restrict_sr": "on",
        "include_over_18": "on", "after": "t3_abc123", "count": "25",
    });
    assert_eq!(fields(supported), json!(["x", "comments", "week", "LocalLLaMA", true, true, "t3_abc123", 25]));
    let unsupported = json!({
        "q": ["first", "second"], "sort": "hot&t=week", "t": "decade", "sr": "../admin", "restrict_sr": "on",
        "after": "t1_comment", "count": "-5",
    });
    assert_eq!(fields(unsupported), json!(["first", "relevance", "all", "", false, false, "", 0]));
}

#[test]
fn sends_sort_time_and_an_explicit_nsfw_choice() {
    let expected = map(&[("sort", "relevance"), ("t", "all"), ("include_over_18", "off")]);
    assert_eq!(options(json!({ "q": "x" })), expected);
}

#[test]
fn limits_to_the_subreddit_and_continues_from_a_page() {
    let query = json!({
        "q": "x", "sort": "top", "t": "month", "sr": "test", "restrict_sr": "on", "include_over_18": "on",
        "after": "t3_next", "count": "25",
    });
    let expected = map(&[
        ("sort", "top"),
        ("t", "month"),
        ("include_over_18", "on"),
        ("restrict_sr", "on"),
        ("type", "link"),
        ("after", "t3_next"),
        ("count", "25"),
    ]);
    assert_eq!(options(query), expected);
}

#[test]
fn keeps_a_subreddit_unlimited_until_the_box_is_checked() {
    let query = json!({ "q": "x", "sr": "test" });
    assert_eq!(parse_search_query(&query).subreddit, "test");
    assert!(!options(query).contains_key("restrict_sr"));
}

/// A link to a search with some options changed, from its first page.
fn href(view: &str, change: impl Fn(&mut Search)) -> (String, BTreeMap<String, String>) {
    let mut search = parse_search_query(&json!({
        "q": "dgx spark", "sort": "new", "t": "week", "sr": "test", "include_over_18": "on", "after": "t3_page2",
        "count": "25",
    }))
    .first_page();
    change(&mut search);
    let url = url::Url::parse("http://x").unwrap().join(&search_href(&search, view)).unwrap();
    (url.path().into(), pairs(url.query().unwrap_or("")))
}

#[test]
fn changes_one_option_and_starts_from_the_first_page() {
    let (path, query) = href("card", |search| search.t = "day".into());
    assert_eq!(path, "/post-search");
    let expected = [("q", "dgx spark"), ("sr", "test"), ("include_over_18", "on"), ("sort", "new"), ("t", "day")];
    let mut expected = map(&expected);
    expected.insert("view".into(), "card".into());
    assert_eq!(query, expected);
}

#[test]
fn searches_within_a_subreddit_and_pages_forward() {
    let (_, within) = href("compact", |search| {
        search.subreddit = "Other".into();
        search.restrict = true;
    });
    assert_eq!([&within["sr"], &within["restrict_sr"], &within["view"]], ["Other", "on", "compact"]);
    let (_, next) = href("compact", |search| {
        search.after = "t3_page3".into();
        search.count = 50;
    });
    assert_eq!([&next["after"], &next["count"], &next["sort"]], ["t3_page3", "50", "new"]);
}
