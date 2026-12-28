use crate::support::{map, pairs};
use reddont::params::Params;
use reddont::utils::reddit_listing::{Listing, is_recent_feed, parse_feed_query};
use serde_json::{Value, json};

const NOW: f64 = 1_800_000_000.0;
const WEEK: f64 = 7.0 * 86400.0;
const SORTS: [&str; 5] = ["hot", "new", "rising", "controversial", "top"];

fn post(id: &str, age: f64) -> Value {
    json!({ "kind": "t3", "data": { "id": id, "name": format!("t3_{id}"), "created_utc": NOW - age } })
}

/// A post with one more field, or another value for one.
fn post_with(id: &str, age: f64, field: &str, value: Value) -> Value {
    let mut post = post(id, age);
    post["data"][field] = value;
    post
}

fn numbered(count: usize) -> Vec<Value> {
    (0..count).map(|number| post(&format!("p{number}"), 60.0)).collect()
}

fn page(items: Vec<Value>, after: Option<&str>) -> Option<Listing> {
    Some(Listing { after: after.map(String::from), items, expires_at: None })
}

/// A feed's page, for which `answer` stands in for Reddit.
fn feed(query: Value, recent_only: bool, mut answer: impl FnMut(&Params) -> Option<Listing>) -> Option<Listing> {
    let query = parse_feed_query(&query, recent_only);
    reddont::browser_listing!(&query, recent_only, NOW, |options| { answer(&options) })
}

fn ids(listing: &Listing) -> Vec<&str> {
    listing.items.iter().map(|post| post["data"]["id"].as_str().unwrap()).collect()
}

/// Where a page starts in `source`, going by the cursor Reddit was given.
fn start(source: &[Value], options: &Params) -> usize {
    options.get("after").map_or(0, |after| source.iter().position(|post| post["data"]["name"] == after).unwrap() + 1)
}

#[track_caller]
fn check_query(query: Value, recent_only: bool, expected: [&str; 3], after: Option<&str>) {
    let query = parse_feed_query(&query, recent_only);
    assert_eq!([&query.sort, &query.t, &query.view], expected);
    assert_eq!(query.after.as_deref(), after);
}

#[test]
fn defaults_to_a_week_and_clamps_older_bookmarked_ranges() {
    check_query(json!({}), true, ["hot", "week", "compact"], None);
    for t in ["month", "year", "all", "invalid", "toString"] {
        check_query(json!({ "t": t }), true, ["hot", "week", "compact"], None);
    }
    for t in ["hour", "day", "week"] {
        assert_eq!(parse_feed_query(&json!({ "t": t }), true).t, t);
    }
}

#[test]
fn validates_sort_cursor_and_view_without_forwarding_arbitrary_input() {
    let invalid = json!({ "sort": "bad", "after": "t1_abc", "view": "bad", "count": "90", "q": "x" });
    check_query(invalid, false, ["hot", "all", "compact"], None);
    let odd = json!({ "sort": ["new", "top"], "after": "t3_abc", "count": "-5", "view": "card" });
    assert_eq!(parse_feed_query(&odd, false).count, 0);
    check_query(odd, false, ["new", "all", "card"], Some("t3_abc"));
}

#[test]
fn only_caps_all_and_popular_including_mixed_case() {
    for name in ["all", "ALL", "Popular"] {
        assert!(is_recent_feed(name), "{name}");
    }
    for name in ["", "test", "test+other", "all+test", "home", "allthings"] {
        assert!(!is_recent_feed(name), "{name}");
    }
    assert_eq!(parse_feed_query(&json!({}), false).t, "all");
    for t in ["hour", "day", "week", "month", "year", "all"] {
        assert_eq!(parse_feed_query(&json!({ "t": t }), false).t, t);
    }
}

#[test]
fn a_community_prefers_recent_posts_but_keeps_every_older_post_and_the_upstream_cursor() {
    for sort in SORTS {
        let source = vec![
            post_with("oldpin", WEEK * 3.0, "stickied", json!(true)),
            post_with("first", 600.0, "score", json!(1)),
            post("old", WEEK + 1.0),
            post_with("second", 60.0, "score", json!(500)),
            post("boundary", WEEK),
        ];
        let mut calls = Vec::new();
        let listing = feed(json!({ "sort": sort }), false, |options| {
            calls.push(pairs(&options.encode()));
            page(source.clone(), Some("t3_boundary"))
        })
        .unwrap();
        assert_eq!(ids(&listing), ["first", "second", "boundary", "oldpin", "old"], "{sort}");
        assert_eq!(listing.after.as_deref(), Some("t3_boundary"));
        assert_eq!(listing.expires_at, None);
        assert_eq!(calls, [map(&[("limit", "25"), ("t", "all"), ("sr_detail", "true")])]);
    }
}

#[test]
fn a_community_with_only_old_or_undated_posts_still_shows() {
    for sort in SORTS {
        let source = vec![
            post("old", WEEK + 1.0),
            post("older", WEEK * 10.0),
            post_with("unknown", 60.0, "created_utc", json!(null)),
        ];
        let listing = feed(json!({ "sort": sort }), false, |_| page(source.clone(), Some("t3_unknown"))).unwrap();
        assert_eq!(listing.items, source, "{sort}");
        assert_eq!((listing.after.as_deref(), listing.expires_at), (Some("t3_unknown"), None));
    }
}

#[test]
fn preserves_all_posts_across_a_page_boundary_after_partitioning() {
    let source = [post("old1", WEEK + 1.0), post("recent1", 60.0), post("old2", WEEK + 1.0), post("recent2", 60.0)];
    let answer = |options: &Params| match options.get("after") {
        Some(_) => page(source[2..].to_vec(), None),
        None => page(source[..2].to_vec(), Some("t3_recent1")),
    };
    let first = feed(json!({ "sort": "hot" }), false, answer).unwrap();
    let next = feed(json!({ "sort": "hot", "after": first.after }), false, answer).unwrap();
    assert_eq!([ids(&first), ids(&next)].concat(), ["recent1", "old1", "recent2", "old2"]);
}

#[test]
fn honors_explicit_historical_ranges_and_distinguishes_empty_listings_from_errors() {
    for t in ["month", "year", "all"] {
        let mut request = Params::new();
        feed(json!({ "sort": "top", "t": t, "after": "t3_next", "count": "25" }), false, |options| {
            request = Params::new().merge(options);
            page(Vec::new(), None)
        });
        assert_eq!(["t", "after", "count"].map(|name| request.get(name)), [Some(t), Some("t3_next"), Some("25")]);
    }
    let empty = feed(json!({}), false, |_| page(Vec::new(), None)).unwrap();
    assert!(empty.items.is_empty() && empty.after.is_none() && empty.expires_at.is_none());
    assert!(feed(json!({}), false, |_| None).is_none());
}

#[test]
fn a_recent_feed_excludes_expired_posts_including_pins_without_reranking() {
    for sort in SORTS {
        let posts = vec![
            post_with("oldpin", WEEK + 1.0, "stickied", json!(true)),
            post_with("first", 600.0, "score", json!(1)),
            post_with("second", 60.0, "score", json!(500)),
            post("boundary", WEEK),
            post("expired", WEEK + 0.001),
            post_with("unknown", 60.0, "created_utc", json!(null)),
            post_with("invalid", 60.0, "created_utc", json!("yesterday")),
            post("future", -1.0),
        ];
        let listing = feed(json!({ "sort": sort }), true, |_| page(posts.clone(), None)).unwrap();
        assert_eq!(ids(&listing), ["first", "second", "boundary"], "{sort}");
        assert_eq!(listing.after, None);
    }
}

#[test]
fn fills_filtered_gaps_across_pages_and_passes_only_listing_parameters() {
    let mut calls = Vec::new();
    let query = json!({ "sort": "hot", "view": "card", "currentUrl": "/r/test", "t": "all" });
    let listing = feed(query, true, |options| {
        calls.push(pairs(&options.encode()));
        match options.get("after") {
            Some(_) => page(numbered(24), Some("t3_p23")),
            None => page(vec![post("old", WEEK + 1.0), post("first", 60.0)], Some("t3_first")),
        }
    })
    .unwrap();
    let common = [("sr_detail", "true"), ("t", "week")];
    // Half of the first page was kept, so 24 more posts take about 48.
    let second = [&common[..], &[("limit", "58"), ("after", "t3_first"), ("count", "2")]].concat();
    assert_eq!(calls, [map(&[&common[..], &[("limit", "25")]].concat()), map(&second)]);
    let filled: Vec<String> = (0..24).map(|number| format!("p{number}")).collect();
    assert_eq!(ids(&listing)[0], "first");
    assert_eq!(ids(&listing)[1..], filled);
    assert_eq!(listing.after.as_deref(), Some("t3_p23"));
}

/// Answers with each page in turn, and says how many were asked for.
fn feed_of(pages: Vec<(Vec<Value>, Option<&str>)>, query: Value) -> (Listing, usize) {
    let mut calls = 0;
    let listing = feed(query, true, |_| {
        calls += 1;
        page(pages[calls - 1].0.clone(), pages[calls - 1].1)
    });
    (listing.unwrap(), calls)
}

#[test]
fn continues_past_an_entirely_old_hot_page_and_deduplicates_overlapping_pages() {
    let pages = vec![
        (vec![post("old", WEEK + 1.0)], Some("t3_old")),
        (vec![post("first", 60.0)], Some("t3_first")),
        (vec![post("first", 60.0), post("second", 60.0)], None),
    ];
    let (listing, calls) = feed_of(pages, json!({ "sort": "hot" }));
    assert_eq!(ids(&listing), ["first", "second"]);
    assert_eq!(calls, 3);
}

#[test]
fn does_not_skip_excess_upstream_posts_at_the_visible_page_boundary() {
    let source = numbered(29);
    let answer = |options: &Params| page(source[start(&source, options)..].to_vec(), None);
    let first = feed(json!({}), true, answer).unwrap();
    let next = feed(json!({ "after": first.after, "count": "25" }), true, answer).unwrap();
    assert_eq!(first.after.as_deref(), Some("t3_p24"));
    assert_eq!([first.items, next.items].concat(), source);
    assert_eq!(next.after, None);
}

#[test]
fn new_stops_at_the_age_boundary_but_not_at_an_expired_announcement() {
    let pin = post_with("pin", WEEK + 1.0, "stickied", json!(true));
    let pages = vec![
        (vec![pin, post("first", 60.0)], Some("t3_first")),
        (vec![post("boundary", WEEK), post("old", WEEK + 1.0)], Some("t3_old")),
    ];
    let (listing, calls) = feed_of(pages, json!({ "sort": "new" }));
    assert_eq!(ids(&listing), ["first", "boundary"]);
    assert_eq!((listing.after, calls), (None, 2));
}

#[test]
fn enforces_the_narrower_hour_and_day_ranges_locally_too() {
    for (t, age) in [("hour", 3600.0), ("day", 86400.0)] {
        let listing = feed(json!({ "t": t }), true, |_| page(vec![post("edge", age), post("old", age + 1.0)], None));
        assert_eq!(ids(&listing.unwrap()), ["edge"], "{t}");
    }
}

#[test]
fn bounds_sparse_scans_while_keeping_an_advancing_continuation() {
    let mut calls = 0;
    let listing = feed(json!({}), true, |_| {
        calls += 1;
        page(vec![post(&format!("old{calls}"), WEEK + 1.0)], Some(&format!("t3_old{calls}")))
    })
    .unwrap();
    assert_eq!(calls, 5);
    assert!(listing.items.is_empty());
    assert_eq!(listing.after.as_deref(), Some("t3_old5"));
}

#[test]
fn refills_in_one_larger_request_rather_than_several_small_ones() {
    // Every `every`th post is recent; Reddit fills each page it's asked for.
    let check = |every: usize, limits: &[usize], kept: usize, after: &str| {
        let age = |number: usize| if number.is_multiple_of(every) { 60.0 } else { WEEK + 1.0 };
        let source: Vec<Value> = (0..400).map(|number| post(&format!("p{number}"), age(number))).collect();
        let mut asked = Vec::new();
        let listing = feed(json!({}), true, |options| {
            let start = start(&source, options);
            assert_eq!(options.get("count").unwrap_or("0"), start.to_string());
            let limit: usize = options.get("limit").unwrap().parse().unwrap();
            asked.push(limit);
            page(source[start..start + limit].to_vec(), Some(&format!("t3_p{}", start + limit - 1)))
        })
        .unwrap();
        assert_eq!((asked.as_slice(), listing.items.len(), listing.after.as_deref()), (limits, kept, Some(after)));
    };
    check(1, &[25], 25, "t3_p24");
    check(2, &[25, 28], 25, "t3_p48");
    // Never more than Reddit lists at once, nor much past 100 posts in all.
    check(5, &[25, 100], 25, "t3_p120");
    check(500, &[25, 100], 1, "t3_p124");
}

#[test]
fn stops_on_repeated_cursors_including_a_cursor_supplied_by_the_browser() {
    let (listing, calls) = feed_of(vec![(Vec::new(), Some("t3_start"))], json!({ "after": "t3_start" }));
    assert!(listing.items.is_empty() && listing.after.is_none() && listing.expires_at.is_none());
    assert_eq!(calls, 1);
}

#[test]
fn keeps_an_empty_success_distinct_from_upstream_failure_including_during_refill() {
    let empty = feed(json!({}), true, |_| page(Vec::new(), None)).unwrap();
    assert!(empty.items.is_empty() && empty.after.is_none() && empty.expires_at.is_none());
    assert!(feed(json!({}), true, |_| None).is_none());
    let refill = |options: &Params| match options.get("after") {
        Some(_) => None,
        None => page(vec![post("first", 60.0)], Some("t3_first")),
    };
    assert!(feed(json!({}), true, refill).is_none());
}

#[test]
fn expires_restored_pages_when_the_oldest_displayed_post_leaves_the_range() {
    for (t, age) in [("hour", 3600.0), ("day", 86400.0), ("week", WEEK)] {
        let posts = vec![post("first", 60.0), post("oldest", age - 10.0)];
        let listing = feed(json!({ "t": t }), true, |_| page(posts.clone(), None)).unwrap();
        assert_eq!(listing.expires_at, Some((NOW + 10.0) * 1000.0), "{t}");
    }
}
