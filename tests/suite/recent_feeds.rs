//! Home, all and popular show the past week only; communities show everything,
//! recent posts first.
use crate::site::Site;
use crate::support::{assert_has, assert_lacks, captures, merge, now};
use crate::web::{Reply, Sent};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const READER: i64 = 1;
const UNSUBSCRIBED: i64 = 2;
/// Reddit's first pages for them hold nothing recent.
const SPARSE: i64 = 3;

const DAY: i64 = 86400;
const SORTS: [&str; 5] = ["hot", "new", "rising", "controversial", "top"];

fn post(id: &str, age: i64, changes: Value) -> Value {
    let data = json!({
        "id": id, "name": format!("t3_{id}"), "author": "poster", "subreddit": "test", "title": format!("Feed post {id}"),
        "created": now() - age, "created_utc": now() - age, "num_comments": 2, "score": 40, "ups": 40, "is_self": true,
        "domain": "self.test", "permalink": format!("/r/test/comments/{id}/post/"),
        "url": format!("https://www.reddit.com/r/test/comments/{id}/post/"),
    });
    json!({ "kind": "t3", "data": merge(data, changes) })
}

/// Age and score vary independently of Reddit's order. Sorting here would
/// change the expected sequence, even though all these posts are recent.
fn fresh(number: i64) -> Value {
    post(&format!("recent{number}"), 60 + number % 7 * 3600, json!({ "score": number % 5 * 100 }))
}

fn stale(number: i64) -> Value {
    post(&format!("expired{number}"), 8 * DAY, json!({}))
}

fn reddit(sent: &Sent) -> Reply {
    let path = sent.url.path().trim_end_matches(".json");
    let (community, sort) = path.rsplit_once('/').unwrap();
    if sort == "about" {
        return Reply::json(json!({ "data": { "display_name": "test", "subscribers": 1200 } }));
    }
    assert!(SORTS.contains(&sort), "nothing should ask for {path}");
    let mut source = vec![post("oldpin", 20 * DAY, json!({ "stickied": true }))];
    if sent.header("authorization") == Some("Bearer sparse") {
        source.extend((0..150).map(stale).chain((0..60).map(fresh)));
    } else if community == "/r/quiet" {
        source.extend((0..40).map(stale));
    } else if sort == "new" {
        source.extend((0..60).map(|number| post(&format!("recent{number}"), 60 + number * 3600, json!({}))));
        source.push(stale(0));
    } else {
        source.extend((0..60).flat_map(|number| [stale(number), fresh(number)]));
    }
    // These two native sorts honor time ranges. Catch an accidental week
    // request that would still hide a quiet community upstream.
    if ["top", "controversial"].contains(&sort) {
        let range = match sent.param("t").as_str() {
            "hour" => 3600,
            "day" => DAY,
            "week" => 7 * DAY,
            "month" => 30 * DAY,
            "year" => 365 * DAY,
            _ => i64::MAX / 2,
        };
        source.retain(|post| post["data"]["created_utc"].as_i64().unwrap() >= now() - range);
    }
    let after = sent.param("after");
    let start = source.iter().position(|post| post["data"]["name"] == *after).map_or(0, |last| last + 1);
    let end = (start + sent.param("limit").parse().unwrap_or(25)).min(source.len());
    let next = (end < source.len()).then(|| source[end - 1]["data"]["name"].clone());
    Reply::json(json!({ "data": { "children": source[start..end], "after": next } }))
}

async fn site() -> Site {
    let site = Site::start(&[], reddit).await;
    for (id, token) in [(READER, "feeds"), (UNSUBSCRIBED, "feeds"), (SPARSE, "sparse")] {
        let credential = json!({ "authorization": format!("Bearer {token}") }).to_string();
        let sql = "INSERT INTO users (id, username, redditAuthHeaders) VALUES (?1, 'reader' || ?1, ?2)";
        site.run(sql, (id, credential));
    }
    for subreddit in ["test", "other"] {
        site.run("INSERT INTO subscriptions (user_id, subreddit) VALUES (?, ?)", (READER, subreddit));
    }
    site
}

/// The IDs of the posts shown, in order.
fn titles(html: &str) -> Vec<String> {
    captures(html, ">Feed post ([a-z0-9]+)</a>")
}

fn recent(count: usize) -> Vec<String> {
    (0..count).map(|number| format!("recent{number}")).collect()
}

/// Every page of a feed as infinite scroll loads them, each as its titles and
/// when it goes stale.
async fn pages(site: &Site, feed: &str, query: &str) -> Vec<(Vec<String>, Value)> {
    let mut pages: Vec<(Vec<String>, Value)> = Vec::new();
    let mut after = String::new();
    for _ in 0..10 {
        let count: usize = pages.iter().map(|(titles, _)| titles.len()).sum();
        let route = format!("/api/r/{feed}/posts?{query}&after={after}&count={count}");
        let body = site.get(&route).by(READER).await.json();
        pages.push((titles(body["html"].as_str().unwrap()), body["expiresAt"].clone()));
        let Some(next) = body["after"].as_str() else { return pages };
        after = next.into();
    }
    panic!("the feed never ended")
}

fn all_titles(pages: Vec<(Vec<String>, Value)>) -> Vec<String> {
    pages.into_iter().flat_map(|(titles, _)| titles).collect()
}

#[tokio::test]
async fn home_all_and_popular_show_the_past_week_in_reddits_order() {
    let site = site().await;
    for sort in SORTS {
        for route in ["/", "/r/all", "/r/popular", "/r/Popular"] {
            let page = site.get(&format!("{route}?sort={sort}&t=all")).by(READER).await;
            assert_eq!(titles(page.html()), recent(25), "{sort} {route}");
            assert_has(page.html(), "t=week");
        }
    }
}

#[tokio::test]
async fn recent_feeds_page_through_every_post_once() {
    let site = site().await;
    for sort in SORTS {
        for feed in ["home", "all"] {
            let found = all_titles(pages(&site, feed, &format!("sort={sort}&t=year")).await);
            assert_eq!(found, recent(60), "{sort} {feed}");
        }
    }
}

#[tokio::test]
async fn a_page_with_nothing_recent_keeps_a_link_to_the_next() {
    let site = site().await;
    let page = site.get("/r/all").by(SPARSE).await;
    assert_has(page.html(), "No posts from the past week on this page.");
    assert_has(page.html(), "after=t3_expired123");
    let body = site.get("/api/r/all/posts?sort=hot").by(SPARSE).await.json();
    assert_eq!((&body["empty"], &body["after"]), (&json!(true), &json!("t3_expired123")));
    assert_has(body["html"].as_str().unwrap(), "after=t3_expired123");
    let next = site.get("/api/r/all/posts?after=t3_expired123").by(SPARSE).await.json();
    assert_eq!(titles(next["html"].as_str().unwrap()), recent(25));
}

#[track_caller]
fn assert_recent_first(titles: &[String]) {
    let is_recent = |title: &&String| title.starts_with("recent");
    let recent: Vec<&String> = titles.iter().filter(is_recent).collect();
    assert_eq!(titles.iter().take(recent.len()).collect::<Vec<_>>(), recent);
}

#[tokio::test]
async fn communities_keep_older_posts_after_the_recent_ones() {
    let site = site().await;
    for sort in SORTS {
        for route in ["/r/test", "/r/test+other"] {
            let page = site.get(&format!("{route}?sort={sort}")).by(READER).await;
            let names = titles(page.html());
            assert_eq!((names.len(), names[0].as_str()), (25, "recent0"));
            assert!(names.contains(&"oldpin".to_string()));
            assert_recent_first(&names);
        }

        // Continuing the reordered pages loses and repeats nothing.
        let pages = pages(&site, "test+other", &format!("sort={sort}")).await;
        for (titles, _) in &pages {
            assert_recent_first(titles);
        }
        let found = all_titles(pages);
        let old = (0..if sort == "new" { 1 } else { 60 }).map(|number| format!("expired{number}"));
        let expected: BTreeSet<String> = recent(60).into_iter().chain(old).chain(["oldpin".into()]).collect();
        assert_eq!(found.len(), expected.len(), "{sort}");
        assert_eq!(BTreeSet::from_iter(found), expected, "{sort}");
    }
}

#[tokio::test]
async fn quiet_communities_page_through_all_their_old_posts() {
    let site = site().await;
    let old: Vec<String> =
        ["oldpin".into()].into_iter().chain((0..40).map(|number| format!("expired{number}"))).collect();
    for sort in SORTS {
        let page = site.get(&format!("/r/quiet?sort={sort}")).by(READER).await;
        assert_eq!(titles(page.html()).len(), 25);
        assert_lacks(page.html(), "No posts");
        let pages = pages(&site, "quiet", &format!("sort={sort}")).await;
        assert!(pages.iter().all(|(_, expires)| expires.is_null()));
        assert_eq!(all_titles(pages), old, "{sort}");
    }
}

#[tokio::test]
async fn home_without_subscriptions_is_all_and_keeps_the_readers_place() {
    let site = site().await;
    let home = site.get("/?t=all").by(UNSUBSCRIBED).await;
    assert_has(home.goes_to(), "/r/all?sort=hot&t=week");
    let further = site.get("/?sort=new&view=card&after=t3_abc&count=25").by(UNSUBSCRIBED).await;
    assert_eq!(further.goes_to(), "/r/all?sort=new&t=week&view=card&after=t3_abc&count=25");

    let body = site.get("/api/r/home/posts?t=all").by(UNSUBSCRIBED).await.json();
    assert_eq!(titles(body["html"].as_str().unwrap()), recent(25));
    assert!(body["expiresAt"].as_f64().unwrap() > now() as f64 * 1000.0);
}

#[tokio::test]
async fn reddit_is_asked_for_a_range_that_fits_the_feed_as_the_reader() {
    let site = site().await;
    // Home lists its subscriptions alphabetically.
    for (feed, asked_as, given, expected) in [
        ("home", "other+test", "year", "week"),
        ("all", "all", "all", "week"),
        ("popular", "popular", "month", "week"),
        ("quiet", "quiet", "month", "month"),
        ("quiet", "quiet", "year", "year"),
        ("quiet", "quiet", "all", "all"),
    ] {
        site.web.forget();
        site.get(&format!("/api/r/{feed}/posts?sort=top&t={given}")).by(READER).await;
        let sent = site.web.sent();
        assert!(!sent.is_empty());
        for sent in sent {
            assert_eq!(sent.url.path(), format!("/r/{asked_as}/top"));
            assert_eq!((sent.param("t").as_str(), sent.param("sr_detail").as_str()), (expected, "true"));
            assert!(!sent.params().contains_key("view"));
            assert_eq!(sent.header("authorization"), Some("Bearer feeds"));
        }
    }
}
