use crate::render::render;
use crate::support::{assert_has, assert_lacks, assert_matches, capture, merge, now, pairs};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn user() -> Value {
    json!({
        "username": "reader", "themePreference": "res", "infiniteScroll": 0, "highResThumbnails": 1,
        "showNsfwThumbnails": 0,
    })
}

fn community(name: &str) -> Value {
    json!({ "kind": "t5", "data": {
        "display_name": name, "public_description": format!("About {name}"), "subscribers": 1234,
        "created_utc": now() - 86400 * 70,
    } })
}

fn results_with(query: Value, changes: Value) -> String {
    let post = json!({ "kind": "t3", "data": {
        "id": "abc123", "author": "tester", "created": now() - 120, "subreddit": "LocalLLaMA",
        "title": "A search result", "domain": "self.LocalLLaMA", "is_self": true, "ups": 5, "num_comments": 2,
        "url": "https://www.reddit.com/r/LocalLLaMA/comments/abc123/a/", "permalink": "/r/LocalLLaMA/comments/abc123/a/",
    } });
    let locals = json!({
        "search": query, "items": [post], "after": "t3_next",
        "communities": [community("DGX_Spark"), community("DGX_Spark_Talk")], "message": "showing 1 results",
        "subscribedSubs": ["dgx_spark_talk"], "currentUrl": "/post-search", "user": user(), "query": query,
        "navSubscriptions": [],
    });
    render("post-search", merge(locals, changes))
}

fn results(query: Value) -> String {
    results_with(query, json!({}))
}

/// The query of the link the pattern finds.
fn link(html: &str, pattern: &str) -> BTreeMap<String, String> {
    let href = capture(html, pattern).replace("&amp;", "&");
    pairs(href.split_once('?').unwrap().1)
}

#[track_caller]
fn assert_params(params: &BTreeMap<String, String>, expected: &[(&str, &str)]) {
    for (name, value) in expected {
        assert_eq!(params.get(*name).map(String::as_str), Some(*value), "{name}");
    }
}

#[test]
fn the_search_page_offers_sort_time_and_nsfw_options() {
    let html = render("search", json!({ "search": {}, "user": user(), "query": {}, "navSubscriptions": [] }));
    for part in [
        r#"<select name="sort">"#,
        r#"<option value="relevance" selected>relevance</option>"#,
        r#"<option value="all" selected>all time</option>"#,
        r#"<option value="hour">this hour</option>"#,
        r#"name="include_over_18" value="on""#,
    ] {
        assert_has(&html, part);
    }
    assert_lacks(&html, r#"name="restrict_sr""#);
}

#[test]
fn results_keep_the_chosen_options_in_the_form() {
    let html =
        results(json!({ "q": "dgx", "sort": "top", "t": "week", "sr": "anticapitalism", "include_over_18": "on" }));
    for part in [
        r#"value="dgx" required"#,
        r#"<option value="top" selected>top</option>"#,
        r#"<option value="week" selected>this week</option>"#,
        "limit my search to r/anticapitalism",
        r#"name="restrict_sr" value="on""#,
        r#"name="include_over_18" value="on" checked"#,
        r#"<input type="hidden" name="sr" value="anticapitalism">"#,
    ] {
        assert_has(&html, part);
    }
    assert_lacks(&html, r#"name="restrict_sr" value="on" checked"#);
}

#[test]
fn results_menus_change_the_sort_or_time_range() {
    let html = results(json!({ "q": "dgx", "sort": "new", "t": "week" }));
    assert_has(&html, "<summary>new</summary>");
    assert_has(&html, "<summary>past week</summary>");
    let comments = link(&html, r#"<a class="choice" href="([^"]+)">comments</a>"#);
    assert_params(&comments, &[("q", "dgx"), ("sort", "comments"), ("t", "week")]);
    let day = link(&html, r#"<a class="choice" href="([^"]+)">past 24 hours</a>"#);
    assert_params(&day, &[("q", "dgx"), ("sort", "new"), ("t", "day")]);
    assert_matches(&html, r#"<a class="choice selected" href="[^"]+">past week</a>"#);
}

#[test]
fn results_list_matching_subreddits_with_join_and_search_within_links() {
    let html = results(json!({ "q": "dgx", "t": "week" }));
    for part in [
        r#"<a href="/r/DGX_Spark?view=compact">DGX_Spark</a>"#,
        r#"data-join-sub="DGX_Spark" data-joined="0""#,
        r#"data-join-sub="DGX_Spark_Talk" data-joined="1""#,
        "a community for 2 months",
        r#"href="/sub-search?q=dgx&amp;view=compact">next ›</a>"#,
    ] {
        assert_has(&html, part);
    }
    let within = link(&html, r#"<a class="search-within" href="([^"]+)">search within r/DGX_Spark</a>"#);
    assert_params(&within, &[("q", "dgx"), ("sr", "DGX_Spark"), ("restrict_sr", "on"), ("t", "week")]);
}

#[test]
fn results_page_forward_with_the_same_options() {
    let html = results(json!({ "q": "dgx", "sort": "top", "after": "t3_prev", "count": "25" }));
    let next = link(&html, r#"(?s)<div class="footer-item">.*?<a href="([^"]+)">"#);
    assert_params(&next, &[("q", "dgx"), ("sort", "top"), ("after", "t3_next"), ("count", "26")]);
}

#[test]
fn an_empty_search_shows_the_form_without_results_or_menus() {
    let html = results_with(json!({}), json!({ "items": null, "communities": null, "after": null, "message": null }));
    assert_has(&html, r#"class="search-form""#);
    assert_lacks(&html, "search-menus");
    assert_lacks(&html, "search-communities");
}
