//! A post's comments, and loading more of them.
use crate::site::{Ask, CSRF, Page, Site};
use crate::support::{assert_has, assert_lacks, captures, merge};
use crate::web::{Reply, Sent};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

/// Reads with a token, and without infinite scroll.
const READER: i64 = 1;
const SCROLLER: i64 = 2;
const WITH_COOKIE: i64 = 3;

/// Reddit folds comments whose IDs start with "folded" for their score.
fn comment(id: &str, parent: &str, replies: &[Value]) -> Value {
    let data = json!({
        "id": id, "name": format!("t1_{id}"), "parent_id": parent, "author": format!("reader_{id}"), "score": 3,
        "ups": 3, "created": 1780000000, "edited": false,
        "body_html": format!("&lt;div class=\"md\"&gt;&lt;p&gt;Comment {id}: &amp;lt;script&amp;gt; stays text.&lt;/p&gt;&lt;/div&gt;"),
        "permalink": format!("/r/test/comments/post1/discussion/{id}/"),
        "replies": if replies.is_empty() { json!("") } else { json!({ "kind": "Listing", "data": { "children": replies } }) },
    });
    let folded = json!({
        "collapsed": true, "collapsed_reason": "comment score below threshold", "collapsed_reason_code": "LOW_SCORE",
    });
    json!({ "kind": "t1", "data": if id.starts_with("folded") { merge(data, folded) } else { data } })
}

fn more(children: &[String], parent: &str) -> Value {
    let id = children.first().map_or("_", String::as_str);
    json!({ "kind": "more", "data": { "id": id, "parent_id": parent, "children": children, "count": children.len() } })
}

const POST: &str = "t3_post1";

fn reddit() -> impl Fn(&Sent) -> Reply + Send + Sync {
    let has_failed = AtomicBool::new(false);
    move |sent| {
        let path = sent.url.path();
        if path.starts_with("/api/morechildren") {
            let children = sent.param("children");
            let ids: Vec<&str> = children.split(',').collect();
            assert!(ids.len() <= 100 && sent.param("link_id") == POST);
            if ids[0] == "failure" && !has_failed.swap(true, Ordering::Relaxed) {
                return Reply::new(503, "Try again");
            }
            let mut things = Vec::new();
            if ids.contains(&"c0") {
                things.extend([comment("grandchild", "t1_child", &[]), comment("child", "t1_c0", &[])]);
            }
            let parent = |id: &str| if id.starts_with("reply") { "t1_existing" } else { POST };
            things.extend(ids.iter().filter(|id| **id != "gone").map(|id| comment(id, parent(id), &[])));
            if ids.contains(&"c0") {
                things.push(more(&[], "t1_grandchild"));
            }
            return Reply::json(json!({ "json": { "errors": [], "data": { "things": things } } }));
        }
        assert!(path.starts_with("/comments/"), "nothing should ask for {path}");
        if path.contains("unavailable") {
            return Reply::json(json!({ "message": "Not Found", "error": 404 })).status(404);
        }
        let post = json!({ "kind": "t3", "data": {
            "id": "post1", "author": "poster", "title": "A long discussion", "subreddit": "test", "created": 1780000000,
            "num_comments": 210, "score": 10, "ups": 10, "is_self": true, "domain": "self.test",
            "permalink": "/r/test/comments/post1/discussion/",
            "url": "https://www.reddit.com/r/test/comments/post1/discussion/",
        } });
        let comments = match path.trim_end_matches(".json").split_once("/comment/") {
            Some((_, id)) => vec![comment(id, POST, &[])],
            None => {
                let replies = more(&["reply1".into(), "reply2".into()], "t1_existing");
                let rest: Vec<String> = (0..205).map(|number| format!("c{number}")).collect();
                vec![comment("existing", POST, &[replies]), more(&rest, POST)]
            }
        };
        Reply::json(json!([{ "data": { "children": [post] } }, { "data": { "children": comments } }]))
    }
}

async fn site() -> Site {
    let site = Site::start(&[], reddit()).await;
    let (token, cookie) = (json!({ "authorization": "Bearer mine" }), json!({ "cookie": "reddit_session=mine" }));
    for (id, name, scrolls, credential) in
        [(READER, "reader", 0, &token), (SCROLLER, "scroller", 1, &token), (WITH_COOKIE, "cookie", 0, &cookie)]
    {
        let sql = "INSERT INTO users (id, username, infiniteScroll, redditAuthHeaders) VALUES (?, ?, ?, ?)";
        site.run(sql, (id, name, scrolls, credential.to_string()));
    }
    site
}

/// The form that loads two more comments, with these fields changed.
fn load<'a>(site: &'a Site, changes: &[(&str, &str)]) -> Ask<'a> {
    let usual =
        [("_csrf", CSRF), ("parent_id", POST), ("children", "c0,c1"), ("count", "2"), ("depth", "0"), ("sort", "new")];
    let mut fields = usual.to_vec();
    fields.retain(|(name, _)| !changes.iter().any(|(changed, _)| changed == name));
    fields.extend(changes);
    site.post("/comments/post1/more", &fields).header("accept", "application/json")
}

#[track_caller]
fn html(page: &Page) -> String {
    assert_eq!(page.status, 200, "{}", page.text());
    page.json()["html"].as_str().unwrap().into()
}

#[tokio::test]
async fn both_comment_views_say_whether_the_reader_scrolls_on() {
    let site = site().await;
    for route in ["/comments/post1", "/comments/post1/comment/existing"] {
        for id in [READER, SCROLLER] {
            let page = site.get(route).by(id).await;
            assert_eq!(page.html().contains(r#"data-infinite-scroll="1""#), id == SCROLLER);
        }
    }
}

#[tokio::test]
async fn more_comments_come_with_their_replies_and_a_link_to_go_on() {
    let site = site().await;
    let html = html(&load(&site, &[]).by(READER).await);
    for part in [
        r#"id="c0""#,
        r#"id="c1""#,
        r#"id="child""#,
        r#"id="grandchild""#,
        "/comments/post1/comment/grandchild?sort=new",
        "&lt;script&gt; stays text.",
    ] {
        assert_has(&html, part);
    }
    assert_lacks(&html, "<script>");
    let sent = site.web.sent().pop().unwrap();
    assert_eq!((sent.host(), sent.url.path()), ("oauth.reddit.com", "/api/morechildren"));
    assert_eq!(
        (sent.param("children"), sent.param("sort"), sent.param("link_id")),
        ("c0,c1".into(), "new".into(), POST.into())
    );
    assert_eq!(sent.header("authorization"), Some("Bearer mine"));
}

#[tokio::test]
async fn more_comments_load_through_old_reddit_for_a_cookie() {
    let site = site().await;
    assert_has(&html(&load(&site, &[]).by(WITH_COOKIE).await), r#"id="c0""#);
    let sent = site.web.sent().pop().unwrap();
    assert_eq!((sent.host(), sent.url.path()), ("old.reddit.com", "/api/morechildren.api"));
    assert_eq!((sent.param("children").as_str(), sent.header("cookie")), ("c0,c1", Some("reddit_session=mine")));
}

#[tokio::test]
async fn the_loaded_comments_reddit_folds_are_folded() {
    let site = site().await;
    let html = html(&load(&site, &[("children", "folded1,c5")]).by(READER).await);
    assert_has(&html, r#"<details id="folded1">"#);
    assert_has(&html, r#"<span class="collapsed-reason">comment score below threshold</span>"#);
    assert_has(&html, r#"<details id="c5" open>"#);
}

#[tokio::test]
async fn a_large_group_loads_100_at_a_time_and_the_rest_waits_in_the_next_form() {
    let site = site().await;
    // Reddit's IDs can be 13 characters long.
    let short: Vec<String> = (0..3548).map(|number| format!("c{number}")).collect();
    let long: Vec<String> = (0..11849).map(|number| format!("19r{number:010}")).collect();
    for ids in [short, long] {
        let count = ids.len().to_string();
        let html = html(&load(&site, &[("children", &ids.join(",")), ("count", &count)]).by(READER).await);
        assert_has(&html, &format!(r#"id="{}""#, ids[99]));
        assert_lacks(&html, &format!(r#"id="{}""#, ids[100]));
        assert_has(&html, &format!(r#"name="children" value="{}""#, ids[100..].join(",")));
        assert_has(&html, &format!(r#"name="_csrf" value="{CSRF}""#));
    }
}

#[tokio::test]
async fn nested_groups_keep_their_depth_and_parent() {
    let site = site().await;
    let changes = [("children", "reply1,reply2"), ("parent_id", "t1_existing"), ("depth", "1")];
    let html = html(&load(&site, &changes).by(READER).await);
    for part in [r#"class="comment alt""#, r#"id="reply1""#, r#"id="reply2""#, r##"href="#existing""##] {
        assert_has(&html, part);
    }
}

#[tokio::test]
async fn without_scripts_the_form_opens_a_page() {
    let site = site().await;
    let page = load(&site, &[]).by(READER).header("accept", "text/html").await;
    for part in ["<!DOCTYPE html>", r#"id="c0""#, r#"id="c1""#] {
        assert_has(page.html(), part);
    }
}

#[tokio::test]
async fn a_failure_can_be_tried_again_and_deleted_comments_leave_nothing() {
    let site = site().await;
    assert_eq!(load(&site, &[("children", "failure")]).by(READER).await.status, 502);
    assert_has(&html(&load(&site, &[("children", "failure")]).by(READER).await), r#"id="failure""#);
    assert_eq!(html(&load(&site, &[("children", "gone")]).by(READER).await), "");
}

#[tokio::test]
async fn a_comment_page_that_fails_links_reddits() {
    let site = site().await;
    for (route, reddit) in [
        ("/comments/unavailable", "https://www.reddit.com/comments/unavailable/"),
        ("/comments/post1/comment/unavailable", "https://www.reddit.com/comments/post1/_/unavailable/"),
    ] {
        let page = site.get(route).by(READER).await;
        assert_eq!(page.status, 502);
        for part in [
            "<title>comments unavailable · reddont",
            "Reddit couldn't load these comments.",
            &format!(r#"href="{reddit}""#),
            &format!(r#"href="{route}""#),
        ] {
            assert_has(page.text(), part);
        }
    }
}

#[tokio::test]
async fn a_thread_links_back_to_the_feed_it_was_opened_from_and_nowhere_else() {
    let site = site().await;
    let back = async |from: &str| {
        let page = site.get(&format!("/comments/post1?from={from}")).by(READER).await;
        captures(page.html(), r##"<a class="m-menu-item" href="([^"]*)#post1">"##)
    };
    assert_eq!(back("%2Fr%2Ftest%3Fsort%3Dnew%26view%3Dcard").await, ["/r/test?sort=new&amp;view=card"]);
    for elsewhere in [
        "",
        "javascript%3Aalert(1)%2F%2F",
        "https%3A%2F%2Fevil.example%2F",
        "%2F%2Fevil.example%2F",
        "%2F%5Cevil.example",
    ] {
        assert!(back(elsewhere).await.is_empty(), "{elsewhere}");
    }
}

#[tokio::test]
async fn loading_more_needs_valid_input_a_session_and_the_csrf_token() {
    let site = site().await;
    for changes in [("children", ""), ("children", "c1,../c2"), ("parent_id", "t3_other"), ("parent_id", "bad")] {
        assert_eq!(load(&site, &[changes]).by(READER).await.status, 400, "{changes:?}");
    }
    assert_eq!(load(&site, &[("_csrf", "wrong")]).by(READER).await.status, 403);
    assert!(load(&site, &[]).await.goes_to().starts_with("/login?"));
    assert!(site.web.sent().is_empty());
}
