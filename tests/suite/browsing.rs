//! Subscriptions, search, media pages, and what reddont does with a request
//! before and after a page's own code: its files, its limits, and what a
//! browser may keep.
use crate::site::{CSRF, Page, Site};
use crate::support::{TempDir, assert_has, assert_lacks, assert_matches, capture, now};
use crate::web::{Reply, Sent};
use axum::http::Method;
use serde_json::{Value, json};

const READER: i64 = 1;

fn listing(children: &[Value]) -> Reply {
    Reply::json(json!({ "kind": "Listing", "data": { "after": null, "children": children } }))
}

fn post(id: &str, changes: Value) -> Value {
    let data = json!({
        "id": id, "name": format!("t3_{id}"), "author": "poster", "subreddit": "test", "title": format!("Result {id}"),
        "created": now() - 60, "created_utc": now() - 60, "num_comments": 0, "score": 1, "ups": 1, "is_self": true,
        "domain": "self.test", "permalink": format!("/r/test/comments/{id}/result/"),
        "url": format!("https://www.reddit.com/r/test/comments/{id}/result/"),
    });
    json!({ "kind": "t3", "data": crate::support::merge(data, changes) })
}

/// Searches for "nothing" find no results, and searches for "broken" fail, as
/// does r/broken.
fn reddit(sent: &Sent) -> Reply {
    let query = sent.param("q");
    let found = |things: &[Value]| listing(if query == "nothing" { &[] } else { things });
    let community = |name: &str| {
        let data = json!({ "display_name": name, "public_description": format!("About {name}"), "subscribers": 1200 });
        json!({ "kind": "t5", "data": data })
    };
    if query == "broken" || sent.url.path().starts_with("/r/broken/") {
        return Reply::new(503, "<html>unavailable</html>");
    }
    match (sent.host(), sent.url.path()) {
        // For MEDIA_PROXY to fetch.
        ("i.redd.it", "/drawing.svg") => {
            let drawing = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{}</svg>"#, "<g/>".repeat(1000));
            Reply::new(200, drawing).header("content-type", "image/svg+xml")
        }
        ("i.redd.it", _) => Reply::new(200, "jpeg bytes")
            .header("content-type", "image/jpeg")
            .header("cache-control", "public, max-age=604800"),
        (_, "/subreddits/search.json") => found(&[community("test"), community("Other")]),
        (_, "/search.json") => found(&[post("found", json!({}))]),
        (_, "/r/test/search.json") => listing(&[post("within", json!({}))]),
        (_, "/r/test/about.json") => Reply::json(json!({ "data": {
            "display_name": "test", "subscribers": 1200,
            "description_html": "&lt;div class=\"md\"&gt;&lt;p&gt;Wrap code in &amp;lt;code&amp;gt; tags&lt;/p&gt;&lt;/div&gt;",
        } })),
        (_, "/r/test/hot.json") => {
            let link = "&lt;div class=\"md\"&gt;&lt;p&gt;&lt;a href=\"https://www.reddit.com/r/test/comments/abc123/title/def456/\"&gt;a comment&lt;/a&gt;&lt;/p&gt;&lt;/div&gt;";
            listing(&[post("feed", json!({ "selftext_html": link }))])
        }
        // Share links: www.reddit.com redirects a known one to its post.
        (_, "/r/test/s/Shared1") => {
            Reply::redirect(301, "https://www.reddit.com/r/test/comments/abc123/title/?share_id=x&utm_source=share")
        }
        (_, "/r/test/s/Gone1") => Reply::new(404, "Not found"),
        (_, path) => panic!("nothing should ask for {path}"),
    }
}

async fn site_with(settings: &[(&str, &str)]) -> Site {
    let site = Site::start(settings, reddit).await;
    site.add_user("browser", false);
    site
}

async fn site() -> Site {
    site_with(&[]).await
}

fn subscriptions(site: &Site) -> Vec<String> {
    site.texts("SELECT subreddit FROM subscriptions ORDER BY subreddit")
}

async fn subscribe(site: &Site, subreddits: &[&str]) {
    let page = site.post_json("/subscribe-bulk", json!({ "subreddits": subreddits })).by(READER).await;
    assert_eq!(page.json()["added"], json!(subreddits));
}

#[tokio::test]
async fn subscribing_adds_a_community_once() {
    let site = site().await;
    let subscribe = |name: Value| site.post_json("/subscribe", json!({ "subreddit": name })).by(READER);
    let added = subscribe(json!("r/Test")).await;
    assert_eq!((added.status, added.text()), (201, "Subscribed successfully"));
    let again = subscribe(json!("Test")).await;
    assert_eq!((again.status, again.text()), (400, "Already subscribed to this subreddit"));

    for name in [json!("not a sub"), json!("Test+Other"), json!(""), json!(42)] {
        for route in ["/subscribe", "/unsubscribe"] {
            let page = site.post_json(route, json!({ "subreddit": name })).by(READER).await;
            assert_eq!((page.status, page.text()), (400, "Invalid subreddit"), "{name}");
        }
    }
    assert_eq!(subscriptions(&site), ["Test"]);
}

#[tokio::test]
async fn bulk_subscribing_says_what_was_added_skipped_and_rejected() {
    let site = site().await;
    subscribe(&site, &["Test"]).await;
    let bulk = |body: Value| site.post_json("/subscribe-bulk", body).by(READER);
    let page = bulk(json!({ "subreddits": ["Other", "Test", "bad name", "r/Third"] })).await;
    assert_eq!(page.json(), json!({ "added": ["Other", "Third"], "skipped": ["Test"], "failed": ["bad name"] }));
    assert_eq!(subscriptions(&site), ["Other", "Test", "Third"]);

    for body in [json!({ "subreddits": [] }), json!({ "subreddits": "Test" }), json!({})] {
        let page = bulk(body).await;
        assert_eq!(page.status, 400);
        assert_has(page.json()["error"].as_str().unwrap(), "non-empty array");
    }
}

#[tokio::test]
async fn subscriptions_that_could_not_be_saved_or_removed_are_reported() {
    let site = site().await;
    subscribe(&site, &["Test"]).await;
    let failing = site.failing("INSERT", "subscriptions");
    let page = site.post_json("/subscribe-bulk", json!({ "subreddits": ["Unsaved"] })).by(READER).await;
    assert_eq!(page.json(), json!({ "added": [], "skipped": [], "failed": ["Unsaved"] }));
    drop(failing);
    let failing = site.failing("DELETE", "subscriptions");
    let page = site.post_json("/unsubscribe-all", json!({})).by(READER).await;
    assert_eq!((page.status, page.text()), (500, "Failed to remove subscriptions"));
    drop(failing);
    assert_eq!(subscriptions(&site), ["Test"]);
}

#[tokio::test]
async fn unsubscribing_removes_one_community_or_all_of_them() {
    let site = site().await;
    subscribe(&site, &["Other", "Test", "Third"]).await;
    let page = site.get("/subs?sort=new&view=card").by(READER).await;
    for name in ["Other", "Test", "Third"] {
        assert_has(page.html(), &format!(r#"href="/r/{name}?sort=new&amp;view=card""#));
    }

    let unsubscribe = || site.post_json("/unsubscribe", json!({ "subreddit": "Third" })).by(READER);
    let removed = unsubscribe().await;
    assert_eq!((removed.status, removed.text()), (200, "Unsubscribed successfully"));
    let missing = unsubscribe().await;
    assert_eq!((missing.status, missing.text()), (400, "Subscription not found"));

    let all = site.post_json("/unsubscribe-all", json!({})).by(READER).await;
    assert_eq!(all.json(), json!({ "message": "All subscriptions removed", "count": 2 }));
    assert!(subscriptions(&site).is_empty());
    assert_has(site.get("/subs").by(READER).await.html(), "No subscriptions yet.");
}

#[tokio::test]
async fn community_search_marks_the_readers_subscriptions() {
    let site = site().await;
    subscribe(&site, &["Other"]).await;
    let search = site.get("/search").by(READER).await;
    assert_has(search.html(), r#"action="/sub-search""#);
    assert_has(search.html(), r#"action="/post-search""#);
    assert_lacks(site.get("/sub-search").by(READER).await.html(), "search-results");

    let found = site.get("/sub-search?q=gpu").by(READER).await;
    for part in [
        "showing 2 results",
        r#"id="thinger_Other">unsubscribe</button>"#,
        r#"id="thinger_test">subscribe</button>"#,
        "About test",
    ] {
        assert_has(found.html(), part);
    }
    assert_has(site.get("/sub-search?q=nothing").by(READER).await.html(), "no results found");
    assert_has(site.get("/sub-search?q=broken").by(READER).await.html(), "search failed, try again later");
}

#[tokio::test]
async fn post_search_explains_empty_and_failed_searches() {
    let site = site().await;
    let found = site.get("/post-search?q=gpu").by(READER).await;
    for part in ["showing 1 results", "Result found", "search within r/test"] {
        assert_has(found.html(), part);
    }
    assert_lacks(site.get("/post-search").by(READER).await.html(), "search-message");
    assert_has(site.get("/post-search?q=nothing").by(READER).await.html(), "no results found");
    assert_has(site.get("/post-search?q=broken").by(READER).await.html(), "search failed, try again later");
}

#[tokio::test]
async fn post_search_within_a_community_lists_only_its_posts() {
    let site = site().await;
    let page = site.get("/post-search?q=gpu&sr=test&restrict_sr=on").by(READER).await;
    assert_has(page.html(), "Result within");
    assert_lacks(page.html(), "search within r/test");
    let asked: Vec<String> = site.web.sent().iter().map(|sent| sent.url.path().to_string()).collect();
    assert_eq!(asked, ["/r/test/search.json"]);
}

#[tokio::test]
async fn searching_for_a_reddit_link_opens_it_here() {
    let site = site().await;
    for search in ["/post-search", "/sub-search"] {
        for (link, page) in [
            ("https%3A%2F%2Fwww.reddit.com%2Fr%2Ftest%2Fcomments%2Fabc123%2Ftitle%2F", "/comments/abc123"),
            ("www.reddit.com/r/test/comments/abc123/title/def456/", "/comments/abc123/comment/def456"),
            ("https://old.reddit.com/r/test/&view=compact", "/r/test"),
            ("https://old.reddit.com/r/test/&view=card", "/r/test?view=card"),
            ("https://www.reddit.com/r/test/s/Shared1", "/r/test/s/Shared1"),
        ] {
            assert_eq!(site.get(&format!("{search}?q={link}")).by(READER).await.goes_to(), page, "{search} {link}");
        }
    }
    assert!(site.web.sent().is_empty());

    // Signing in comes first.
    let signed_out = site.get("/post-search?q=https://www.reddit.com/r/test/").await;
    assert_eq!(signed_out.redirect().0, "/login");
    // Text that only mentions a community is searched for.
    assert_has(site.get("/post-search?q=r/test").by(READER).await.html(), "showing 1 results");
}

#[tokio::test]
async fn community_feeds_decode_the_sidebar_once_and_keep_reddit_links_in_reddont() {
    let site = site().await;
    let page = site.get("/r/test").by(READER).await;
    assert_has(page.html(), r#"<div class="md"><p>Wrap code in &lt;code&gt; tags</p></div>"#);
    assert_has(page.html(), r#"<a href="/comments/abc123/comment/def456">a comment</a>"#);
}

#[tokio::test]
async fn share_links_open_their_post_or_the_share_link_on_reddit() {
    let site = site().await;
    assert_eq!(site.get("/r/test/s/Shared1").by(READER).await.goes_to(), "/comments/abc123");
    assert_eq!(site.get("/r/test/s/Gone1").by(READER).await.goes_to(), "https://www.reddit.com/r/test/s/Gone1");
}

#[tokio::test]
async fn infinite_scroll_gets_json_with_a_notice_when_a_feed_fails() {
    let site = site().await;
    let page = site.get("/api/r/broken/posts").by(READER).await;
    assert_eq!((page.status, &page.json()["error"]), (502, &json!("upstream_error")));
    assert_has(page.json()["html"].as_str().unwrap(), "Feed unavailable");
}

#[tokio::test]
async fn media_pages_show_images_and_videos() {
    let site = site().await;
    let image = site.get("/media/https://i.redd.it/photo.JPG").by(READER).await;
    assert_has(image.html(), r#"<img class="media-maximized" src="https://i.redd.it/photo.JPG""#);
    let video = site.get("/media/https://v.redd.it/clip/DASH_720.mp4").by(READER).await;
    assert_has(video.html(), r#"<video class="media-maximized" src="https://v.redd.it/clip/DASH_720.mp4" controls"#);
}

#[tokio::test]
async fn the_offline_page_needs_no_session() {
    assert_has(site().await.get("/offline").cookies("").await.html(), "You're Offline");
}

#[tokio::test]
async fn malformed_identifiers_are_rejected_before_asking_reddit() {
    let site = site().await;
    for (route, message) in [
        ("/r/bad!name", "Invalid subreddit"),
        ("/comments/bad!id", "Invalid submission id"),
        ("/comments/post1/comment/bad!id", "Invalid comment thread identifiers"),
        ("/r/bad!name/s/Shared1", "Invalid share link"),
        ("/r/test/s/bad!id", "Invalid share link"),
    ] {
        let page = site.get(route).by(READER).await;
        assert_eq!((page.status, page.text()), (400, message), "{route}");
    }
    let api = site.get("/api/r/bad!name/posts").by(READER).await;
    assert_eq!((api.status, api.json()), (400, json!({ "error": "Invalid subreddit" })));
    assert!(site.web.sent().is_empty());
}

const STYLESHEET: &str = "body { color: rebeccapurple; }\n";

fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// An installation with a stylesheet of the operator's own.
async fn themed_site() -> (Site, TempDir) {
    let resources = TempDir::new("resources");
    for folder in ["public", "assets", "vendor"] {
        copy_folder(&std::path::Path::new("src").join(folder), &resources.path().join(folder));
    }
    resources.write("public/dusk.css", STYLESHEET);
    let folder = resources.path().to_str().unwrap();
    (site_with(&[("REDDONT_RESOURCES", folder), ("REDDONT_THEME", "dusk")]).await, resources)
}

#[tokio::test]
async fn every_page_uses_the_operators_own_stylesheet() {
    let (site, _resources) = themed_site().await;
    let page = site.get("/subs").by(READER).await;
    let file = site.get(&capture(page.html(), r#"href="(/dusk\.css\?v=[0-9a-f]{12})""#)).await;
    assert_eq!(file.html(), STYLESHEET);
    assert_eq!(file.header("content-type"), Some("text/css; charset=utf-8"));
    assert_eq!(file.header("cache-control"), Some("public, max-age=31536000, immutable"));
}

/// A file's tag, when it changed, and a minute earlier.
fn versions(whole: &Page) -> [String; 3] {
    let modified = whole.header("last-modified").unwrap();
    let earlier = httpdate::parse_http_date(modified).unwrap() - std::time::Duration::from_secs(60);
    [whole.header("etag").unwrap().into(), modified.into(), httpdate::fmt_http_date(earlier)]
}

#[tokio::test]
async fn files_are_sent_again_only_once_they_have_changed() {
    let (site, _resources) = themed_site().await;
    let [etag, modified, earlier] = versions(&site.get("/dusk.css").await);
    let other = r#""other""#;
    for (name, value, status) in [
        ("if-none-match", etag.as_str(), 304),
        ("if-none-match", other, 200),
        ("if-modified-since", &modified, 304),
        ("if-modified-since", &earlier, 200),
        ("if-match", &etag, 200),
        ("if-match", other, 412),
        ("if-unmodified-since", &modified, 200),
        ("if-unmodified-since", &earlier, 412),
    ] {
        assert_eq!(site.get("/dusk.css").header(name, value).await.status, status, "{name}: {value}");
    }
    // A reload asks for the file whatever the browser has.
    let reload = site.get("/dusk.css").header("if-none-match", &etag).header("cache-control", "no-cache").await;
    assert_eq!(reload.status, 200);
}

#[tokio::test]
async fn files_are_sent_in_part_to_a_browser_that_has_the_rest() {
    let (site, _resources) = themed_site().await;
    let [etag, modified, earlier] = versions(&site.get("/dusk.css").await);
    let some = (206, Some(format!("bytes 5-9/{}", STYLESHEET.len())), &STYLESHEET[5..10]);
    let all = (200, None, STYLESHEET);
    for (name, value, expected) in [
        ("accept", "*/*", &some),
        ("if-range", etag.as_str(), &some),
        ("if-range", &modified, &some),
        ("if-range", r#""other""#, &all),
        ("if-range", &earlier, &all),
        ("range", "bytes=-0", &(416, Some(format!("bytes */{}", STYLESHEET.len())), "")),
    ] {
        let page = site.get("/dusk.css").header("range", "bytes=5-9").header(name, value).await;
        let range = page.header("content-range").map(String::from);
        assert_eq!(&(page.status, range, page.text()), expected, "{name}: {value}");
    }
}

#[tokio::test]
async fn head_answers_with_the_size_and_no_contents() {
    let (site, _resources) = themed_site().await;
    for (route, least) in [("/dusk.css", STYLESHEET.len()), ("/subs", 1000)] {
        let page = site.ask(Method::HEAD, route).by(READER).await;
        assert_eq!((page.status, page.text()), (200, ""));
        let size: usize = page.header("content-length").unwrap().parse().unwrap();
        assert!(size >= least, "{route}: {size}");
        assert!(route != "/dusk.css" || size == least);
    }
}

#[tokio::test]
async fn pages_are_sent_again_only_once_they_have_changed() {
    let site = site().await;
    let page = site.get("/subs").by(READER).await;
    let etag = page.header("etag").unwrap();
    assert_matches(etag, r#"^W/"[0-9a-f]+-"#);
    let again = site.get("/subs").by(READER).header("if-none-match", etag).await;
    assert_eq!((again.status, again.header("content-type"), again.text()), (304, None, ""));
}

#[tokio::test]
async fn pages_exist_only_where_reddont_has_one() {
    let site = site().await;
    for route in ["/nowhere", "/r//hot", "/comments/abc/def/ghi/jkl"] {
        let page = site.get(route).by(READER).await;
        assert_eq!(page.status, 404, "{route}");
        assert_has(page.text(), &format!("Cannot GET {route}"));
    }
    assert_eq!(site.post_json("/nowhere", json!({})).by(READER).await.status, 404);
    let put = site.ask(Method::PUT, "/subs").by(READER).header("x-csrf-token", CSRF).await;
    assert_eq!(put.status, 404);
    assert_has(put.text(), "Cannot PUT /subs");
}

#[tokio::test]
async fn pages_that_fail_say_only_that_they_did() {
    let site = site().await;
    let locked = site.locked();
    assert_eq!(site.post_json("/subscribe", json!({ "subreddit": "test" })).await.status, 302);
    let failed = site.get("/register").await;
    assert_eq!(failed.status, 500);
    assert_has(failed.text(), "<pre>Internal Server Error</pre>");
    drop(locked);
    assert_has(&site.log(), "[ERROR] GET /register failed database is locked");
}

#[tokio::test]
async fn bodies_reddont_cannot_read_are_refused() {
    let site = site().await;
    let send = |body: &str| site.post_json("/subscribe", json!({})).by(READER).body(body);
    assert_eq!(send("{").await.status, 400);
    assert_eq!(send("7").await.status, 400);
    assert_eq!(send(&format!(r#"{{"subreddit":"{}"}}"#, "x".repeat(200 * 1024))).await.status, 413);
    assert_eq!(send("{}").header("content-encoding", "gzip").await.status, 415);
    // These have no community to subscribe to.
    assert_eq!(send("").await.text(), "Invalid subreddit");
    assert_eq!(send("test").header("content-type", "text/plain").await.text(), "Invalid subreddit");
}

#[tokio::test]
async fn a_client_past_its_budget_waits_for_the_next_window() {
    let site = site_with(&[("RATE_LIMIT", "2")]).await;
    let mut answers = Vec::new();
    for _ in 0..3 {
        answers.push(site.get("/login").cookies("").await);
    }
    let seen: Vec<_> = answers.iter().map(|page| (page.status, page.header("ratelimit-remaining").unwrap())).collect();
    assert_eq!(seen, [(200, "1"), (200, "0"), (429, "0")]);
    assert!(answers[2].text().starts_with("Too many requests"));
    let wait: u32 = answers[2].header("retry-after").unwrap().parse().unwrap();
    assert!((1..=900).contains(&wait), "{wait}");
    // The files a page needs don't count.
    assert_eq!(site.get("/styles.css").await.status, 200);
}

/// A page rate limit of 3: one page of thumbnails would use it up if the proxy
/// counted against it.
async fn media_site(mode: &str) -> Site {
    site_with(&[("MEDIA_PROXY", mode), ("RATE_LIMIT", "3")]).await
}

#[tokio::test]
async fn with_a_media_proxy_signed_in_readers_get_files_past_the_rate_limit_and_without_cookies() {
    for (mode, downloads) in [("stream", 5), ("disk", 1)] {
        let site = media_site(mode).await;
        let page = site.get("/media/https://i.redd.it/photo.JPG").by(READER).await;
        assert_has(page.html(), r#"<img class="media-maximized" src="/proxy/i.redd.it/photo.JPG""#);
        for _ in 0..5 {
            let file = site.get("/proxy/i.redd.it/photo.JPG").by(READER).await;
            assert_eq!(file.html(), "jpeg bytes");
            assert_eq!(file.header("content-type"), Some("image/jpeg"));
            assert_eq!(file.header("cache-control"), Some("public, max-age=604800"));
            assert!(file.cookies().is_empty());
        }
        assert_eq!(site.web.sent().len(), downloads, "{mode}");
        assert_eq!(site.folder().join("media-cache").exists(), mode == "disk");

        let stranger = site.get("/proxy/i.redd.it/photo.JPG").await;
        assert!(stranger.goes_to().starts_with("/login"));
    }
}

#[tokio::test]
async fn proxied_files_pass_as_reddit_sent_them_even_ones_that_would_compress() {
    for mode in ["stream", "disk"] {
        let site = media_site(mode).await;
        let file = site.get("/proxy/i.redd.it/drawing.svg").by(READER).header("accept-encoding", "gzip, br").await;
        assert_eq!(file.header("content-type"), Some("image/svg+xml"));
        assert_eq!(file.header("content-encoding"), None);
        assert!(file.html().len() > 4000);
    }
}
