//! The API at /api/v1.
use crate::site::{Ask, Site};
use crate::support::{assert_has, assert_lacks};
use crate::web::{Reply, Sent};
use serde_json::{Value, json};

const KEY: &str = "reddont_test_key";
const ATOM: Option<&str> = Some("application/atom+xml; charset=utf-8");

fn listing(posts: &[Value], after: Value) -> Value {
    json!({ "data": { "after": after, "children": posts } })
}

fn post() -> Value {
    json!({ "kind": "t3", "data": {
        "id": "1vi0whp", "name": "t3_1vi0whp", "author": "just_IT_guy", "subreddit": "buildapcsales",
        "title": "[CPU] AMD Ryzen 7 9850X3D - $439.99", "permalink": "/r/buildapcsales/comments/1vi0whp/cpu/",
        "url": "https://www.microcenter.com/product/706001", "created_utc": 1786217886, "score": 42,
        "num_comments": 7, "thumbnail": "default", "selftext": "",
    } })
}

/// Reddit escapes user markup once inside selftext_html; a feed must not
/// unescape it far enough to make it live again.
fn self_post() -> Value {
    json!({ "kind": "t3", "data": {
        "id": "1self", "name": "t3_1self", "author": "poster", "subreddit": "buildapcsales", "title": "a text post",
        "permalink": "/r/buildapcsales/comments/1self/a_text_post/",
        "url": "https://www.reddit.com/r/buildapcsales/comments/1self/a_text_post/", "created_utc": 1786217886,
        "is_self": true, "selftext": "<script>alert(1)</script>",
        "selftext_html": "&lt;!-- SC_OFF --&gt;&lt;div class=\"md\"&gt;&lt;p&gt;&amp;lt;script&amp;gt;alert(1)&amp;lt;/script&amp;gt;&lt;/p&gt;&lt;/div&gt;&lt;!-- SC_ON --&gt;",
    } })
}

fn reddit(sent: &Sent) -> Reply {
    let path = sent.url.path();
    // Reddit answers blocked or failed requests with an HTML error page.
    if sent.url.as_str().contains("broken") {
        return Reply::new(503, "<html>unavailable</html>");
    }
    Reply::json(if path.ends_with("/about") || path.ends_with("/about.json") {
        json!({ "data": { "public_description": "pc sales" } })
    } else if path.contains("/comments/") {
        let comment = json!({ "kind": "t1", "data": {
            "id": "c1", "name": "t1_c1", "author": "alice", "body": "nice", "body_html": "&lt;p&gt;nice&lt;/p&gt;",
            "created_utc": 1786217900, "permalink": "/r/buildapcsales/comments/1vi0whp/cpu/c1/",
        } });
        json!([listing(&[post()], Value::Null), listing(&[comment], Value::Null)])
    } else if path.contains("1self") {
        listing(&[self_post()], Value::Null)
    } else {
        listing(&[post()], json!("t3_next"))
    })
}

async fn site_with(settings: &[(&str, &str)]) -> Site {
    let site = Site::start(settings, reddit).await;
    let id = site.add_user("apitester", false);
    site.app.db.set_api_key(id, Some(KEY)).unwrap();
    site
}

async fn site() -> Site {
    site_with(&[]).await
}

fn get<'a>(site: &'a Site, route: &str) -> Ask<'a> {
    site.get(route).cookies("").header("x-api-key", KEY)
}

#[track_caller]
fn assert_fields(value: &Value, expected: Value) {
    for (name, expected) in expected.as_object().unwrap() {
        assert_eq!(&value[name], expected, "{name}");
    }
}

#[tokio::test]
async fn sources_outside_the_whitelist_are_rejected_before_the_key_is_checked() {
    let mut site = site().await;
    let health = site.get("/api/v1/health").cookies("").await;
    assert_eq!(health.status, 200);
    assert_fields(&health.json(), json!({ "ok": true, "source": "127.0.0.1" }));

    site.set(&[("API_WHITELIST", "10.2.5.50")]);
    let refused = get(&site, "/api/v1/whoami").await;
    assert_eq!(refused.status, 403);
    assert_fields(&refused.json(), json!({ "error": "forbidden", "source": "127.0.0.1" }));
}

#[tokio::test]
async fn the_api_has_a_budget_of_its_own_and_says_when_it_is_used_up() {
    let site = site_with(&[("API_RATE_LIMIT", "1")]).await;
    assert_eq!(site.get("/api/v1/health").await.status, 200);
    let refused = site.get("/api/v1/health").await;
    assert_eq!(refused.status, 429);
    assert!(refused.header("retry-after").is_some());
    let message = "Too many API requests, please try again later.";
    assert_eq!(refused.json(), json!({ "error": "rate_limited", "message": message }));
}

#[tokio::test]
async fn a_key_counts_as_a_header_a_bearer_token_or_a_query_parameter() {
    let site = site().await;
    let route = "/api/v1/whoami";
    assert_eq!(site.get(route).await.status, 401);
    assert_eq!(site.get(route).header("x-api-key", "reddont_wrong").await.status, 401);
    for request in [
        get(&site, route),
        site.get(route).header("authorization", &format!("Bearer {KEY}")),
        site.get(&format!("{route}?api_key={KEY}")),
    ] {
        assert_eq!(request.await.json()["username"], "apitester");
    }
}

#[tokio::test]
async fn a_community_is_an_atom_feed() {
    let site = site().await;
    let feed = get(&site, "/api/v1/r/buildapcsales/new.rss?limit=3").await;
    assert_eq!(feed.header("content-type"), ATOM);
    for part in
        ["<title>newest submissions : buildapcsales</title>", "<subtitle>pc sales</subtitle>", "<id>t3_1vi0whp</id>"]
    {
        assert_has(feed.html(), part);
    }
    assert!(site.web.targets().iter().any(|target| target.contains("/r/buildapcsales/new.json?limit=3")));

    // .atom is an alias, and the bare path is JSON.
    assert_eq!(get(&site, "/api/v1/r/buildapcsales/new.atom").await.header("content-type"), ATOM);
    let bare = get(&site, "/api/v1/r/buildapcsales/new").await;
    assert!(bare.header("content-type").unwrap().starts_with("application/json"));
}

#[tokio::test]
async fn a_feed_names_itself_by_the_address_it_was_asked_for_without_the_key() {
    let site = site().await;
    let route = format!("/api/v1/r/buildapcsales/new?format=rss&api_key={KEY}&limit=5");
    let feed = site.get(&route).header("host", "reddont.example").header("x-forwarded-proto", "https").await;
    let address = "://reddont.example/api/v1/r/buildapcsales/new";
    assert_has(feed.html(), &format!(r#"<link rel="self" href="http{address}?format=rss&amp;limit=5""#));
    assert_lacks(feed.html(), KEY);
    let feed =
        site.get(&format!("/api/v1/r/buildapcsales/new.rss?api_key={KEY}")).header("host", "reddont.example").await;
    assert_has(feed.html(), &format!(r#"<link rel="self" href="http{address}.rss""#));
    assert_lacks(feed.html(), KEY);

    // A trusted proxy says which scheme the reader used.
    let site = site_with(&[("REVERSE_PROXY_WHITELIST", "127.0.0.1")]).await;
    let request = get(&site, "/api/v1/r/buildapcsales/new.atom").header("host", "reddont.example");
    let feed = request.header("x-forwarded-proto", "https").await;
    assert_has(feed.html(), &format!(r#"<link rel="self" href="https{address}.atom""#));
}

#[tokio::test]
async fn a_discussion_is_a_feed_of_its_comments() {
    let feed = get(&site().await, "/api/v1/comments/1vi0whp.rss").await;
    assert_has(feed.html(), "<id>t1_c1</id>");
    assert_has(feed.html(), "&lt;p&gt;nice&lt;/p&gt;");
}

#[tokio::test]
async fn the_key_owners_reddit_credential_goes_with_every_kind_of_request() {
    let site = site().await;
    get(&site, "/api/v1/r/buildapcsales/new.json").await;
    let anonymous = &site.web.sent()[0];
    assert_eq!((anonymous.header("authorization"), anonymous.header("cookie")), (None, None));
    assert_has(anonymous.header("user-agent").unwrap(), "Mozilla/5.0");

    let store = |credential: Value| site.run("UPDATE users SET redditAuthHeaders = ?", [credential.to_string()]);
    store(json!({ "authorization": "Bearer burner", "cookie": "reddit_session=burner" }));
    site.web.answer(reddit);
    get(&site, "/api/v1/r/buildapcsales/new.json").await;
    let sent = &site.web.sent()[0];
    assert_eq!(sent.header("authorization"), Some("Bearer burner"));
    assert_eq!(sent.header("cookie"), Some("reddit_session=burner"));

    store(json!({ "authorization": "Bearer burner" }));
    site.web.answer(reddit);
    for route in ["r/buildapcsales/new.rss", "comments/1vi0whp.json", "search.json?q=gpu"] {
        assert_eq!(get(&site, &format!("/api/v1/{route}")).await.status, 200);
    }
    assert!(site.web.sent().len() >= 3);
    for sent in site.web.sent() {
        assert_eq!(sent.header("authorization"), Some("Bearer burner"));
    }
}

#[tokio::test]
async fn quoted_markup_stays_inert_in_feeds_and_is_decoded_once_for_json() {
    let site = site().await;
    let feed = get(&site, "/api/v1/r/1self/new.rss").await;
    // One decode yields Reddit's wrapper markup, but the body text stays
    // escaped, exactly as Reddit serves it.
    assert_has(feed.html(), "&lt;div class=&quot;md&quot;&gt;");
    assert_has(feed.html(), "&amp;lt;script&amp;gt;");
    assert_lacks(feed.html(), "&lt;script&gt;alert(1)");

    let body = get(&site, "/api/v1/r/1self/new.json").await.json();
    let html = body["posts"][0]["selftext_html"].as_str().unwrap();
    assert_has(html, r#"<div class="md">"#);
    assert_has(html, "&lt;script&gt;");
}

#[tokio::test]
async fn json_has_normalized_posts_or_reddits_own_with_raw() {
    let site = site().await;
    let body = get(&site, "/api/v1/r/buildapcsales/new.json").await.json();
    assert_fields(
        &body,
        json!({ "kind": "listing", "subreddit": "buildapcsales", "sort": "new", "after": "t3_next", "count": 1 }),
    );
    assert_fields(
        &body["posts"][0],
        json!({
            "id": "1vi0whp", "author": "just_IT_guy", "score": 42, "created_iso": "2026-08-08T19:38:06.000Z",
            "permalink": "https://www.reddit.com/r/buildapcsales/comments/1vi0whp/cpu/",
        }),
    );

    let raw = get(&site, "/api/v1/r/buildapcsales/new.json?raw=1").await.json();
    assert_eq!(raw["posts"][0], post());
    let raw = get(&site, "/api/v1/comments/1vi0whp.json?raw=1").await.json();
    assert_eq!(raw["submission"], post());
    assert_eq!((&raw["comments"][0]["kind"], &raw["comments"][0]["data"]["body"]), (&json!("t1"), &json!("nice")));
}

#[tokio::test]
async fn a_communitys_details_are_json_only() {
    let site = site().await;
    for route in ["/api/v1/r/buildapcsales/about.json", "/api/v1/r/buildapcsales/about"] {
        let about = get(&site, route).await.json();
        assert_fields(&about, json!({ "kind": "about", "name": "buildapcsales", "public_description": "pc sales" }));
    }
    let raw = get(&site, "/api/v1/r/buildapcsales/about.json?raw=1").await.json();
    assert_eq!(raw, json!({ "public_description": "pc sales" }));

    let asked = site.web.sent().len();
    assert_eq!(get(&site, "/api/v1/r/buildapcsales/about.rss").await.status, 400);
    assert_eq!(get(&site, "/api/v1/r/buildapcsales+hardwareswap/about.json").await.status, 400);
    assert_eq!(site.web.sent().len(), asked);
}

#[tokio::test]
async fn invalid_requests_are_refused_without_asking_reddit() {
    let site = site().await;
    for route in ["r/not%20a%20sub/new.json", "r/not%20a%20sub", "comments/abc!def.json", "search.json"] {
        let page = get(&site, &format!("/api/v1/{route}")).await;
        assert_eq!((page.status, &page.json()["error"]), (400, &json!("bad_request")), "{route}");
    }
    // An unknown sort in the path isn't replaced.
    let unknown = get(&site, "/api/v1/r/buildapcsales/bogus.json").await;
    assert_eq!(unknown.status, 400);
    assert_has(unknown.json()["message"].as_str().unwrap(), "Unknown sort");
    assert!(site.web.sent().is_empty());
}

#[tokio::test]
async fn unknown_endpoints_are_json_too_without_the_key() {
    let site = site().await;
    let page = site.get(&format!("/api/v1/nonsense?api_key={KEY}")).await;
    let body = page.json();
    assert_eq!((page.status, &body["error"]), (404, &json!("not_found")));
    assert_has(body["message"].as_str().unwrap(), "[redacted]");
    assert_lacks(page.text(), KEY);
}

#[tokio::test]
async fn listing_parameters_reach_reddit_only_when_they_make_sense() {
    let site = site().await;
    assert_eq!(get(&site, "/api/v1/r/buildapcsales.json?sort=bogus").await.json()["sort"], "hot");

    for (query, expected) in [
        ("limit=9999&evil=1", vec![("limit", "100"), ("evil", "")]),
        ("after=t3_abc&before=t3_def&t=WEEK", vec![("after", "t3_abc"), ("before", "t3_def"), ("t", "week")]),
        ("after=t3_a%26b&before=../x&t=decade", vec![("after", ""), ("before", ""), ("t", "")]),
    ] {
        site.web.answer(reddit);
        get(&site, &format!("/api/v1/r/buildapcsales/top.json?{query}")).await;
        for (name, value) in expected {
            assert_eq!(site.web.sent()[0].param(name), value, "{query}");
        }
    }
}

#[tokio::test]
async fn home_combines_the_key_owners_subscriptions_or_falls_back_to_all() {
    let site = site().await;
    let none = get(&site, "/api/v1/subscriptions").await.json();
    assert_eq!(none, json!({ "count": 0, "subscriptions": [] }));
    let feed = get(&site, "/api/v1/home.rss?sort=new").await;
    assert_eq!(feed.header("content-type"), ATOM);
    assert_has(feed.html(), "<title>newest submissions : all</title>");
    assert!(site.web.targets().iter().any(|target| target.contains("/r/all/new.json")));

    for subreddit in ["buildapcsales", "hardwareswap"] {
        site.run("INSERT INTO subscriptions (user_id, subreddit) VALUES (1, ?)", [subreddit]);
    }
    site.web.answer(reddit);
    let home = get(&site, "/api/v1/home.json").await.json();
    assert_fields(&home, json!({ "subreddit": "buildapcsales+hardwareswap", "sort": "hot" }));
    assert_has(&site.web.targets()[0], "/r/buildapcsales+hardwareswap/hot.json");
    let both = get(&site, "/api/v1/subscriptions").await.json();
    assert_eq!(both, json!({ "count": 2, "subscriptions": ["buildapcsales", "hardwareswap"] }));
}

#[tokio::test]
async fn search_covers_a_community_or_the_whole_site() {
    let site = site().await;
    let feed = get(&site, "/api/v1/search.rss?q=ryzen&subreddit=buildapcsales&sort=new").await;
    assert_eq!(feed.header("content-type"), ATOM);
    for part in [
        "<title>search results for &quot;ryzen&quot; : buildapcsales</title>",
        "<id>/r/buildapcsales/search.rss?q=ryzen</id>",
        "<id>t3_1vi0whp</id>",
    ] {
        assert_has(feed.html(), part);
    }
    let sent = &site.web.sent()[0];
    assert_eq!(sent.url.path(), "/r/buildapcsales/search.json");
    // Only submissions, not communities.
    assert_eq!((sent.param("sort"), sent.param("type")), ("new".into(), "link".into()));

    site.web.answer(reddit);
    let body = get(&site, "/api/v1/search?q=%20ryzen%20&sort=NEW;").await.json();
    assert_fields(
        &body,
        json!({ "kind": "search", "query": "ryzen", "subreddit": null, "after": "t3_next", "count": 1 }),
    );
    assert_eq!(body["results"][0]["id"], "1vi0whp");
    assert_eq!(site.web.sent()[0].param("sort"), "");
}

#[tokio::test]
async fn reddits_failures_are_a_502() {
    let site = site().await;
    for route in ["r/broken/new.json", "r/broken/about.json", "comments/broken.rss", "search.json?q=broken"] {
        let page = get(&site, &format!("/api/v1/{route}")).await;
        assert_eq!((page.status, &page.json()["error"]), (502, &json!("upstream_error")), "{route}");
    }
}

#[tokio::test]
async fn unexpected_failures_are_a_plain_500_with_the_key_kept_out_of_the_log() {
    let site = site().await;
    site.db.execute_batch("ALTER TABLE subscriptions RENAME TO subscriptions_unavailable").unwrap();
    let page = site.get(&format!("/api/v1/home.json?api_key={KEY}")).await;
    assert_eq!(page.status, 500);
    assert_eq!(page.json(), json!({ "error": "internal_error", "message": "Failed to handle API request." }));
    assert_has(&site.log(), "API request failed: /api/v1/home.json?api_key=[redacted]");
    assert_lacks(&site.log(), KEY);
}
