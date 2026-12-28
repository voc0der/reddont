//! Saving posts and comments, and the page that lists them.
use crate::site::{Page, Site};
use crate::support::{assert_has, assert_lacks, assert_matches, now};
use crate::web::{Reply, Sent};
use serde_json::{Value, json};

const SAVER: i64 = 1;

fn listing(things: &[Value]) -> Value {
    json!({ "kind": "Listing", "data": { "after": null, "children": things } })
}

fn community() -> Value {
    json!({ "kind": "t5", "data": { "name": "t5_test", "display_name": "test", "subscribers": 1200 } })
}

fn post(id: &str) -> Value {
    json!({ "kind": "t3", "data": {
        "id": id, "name": format!("t3_{id}"), "author": "poster", "subreddit": "test", "subreddit_id": "t5_test",
        "title": format!("Post {id}"), "created": now() - 60, "created_utc": now() - 60, "num_comments": 0, "score": 1,
        "ups": 1, "is_self": true, "domain": "self.test", "permalink": format!("/r/test/comments/{id}/post/"),
        "url": format!("https://www.reddit.com/r/test/comments/{id}/post/"),
    } })
}

/// Like /api/info's comments: no title for the post they're on. "orphan" is on
/// a post Reddit no longer returns, and folded for its score.
fn comment(id: &str) -> Value {
    let is_orphan = id == "orphan";
    let post = if is_orphan { "gone" } else { "a" };
    json!({ "kind": "t1", "data": {
        "id": id, "name": format!("t1_{id}"), "link_id": format!("t3_{post}"), "parent_id": format!("t3_{post}"),
        "author": "commenter", "subreddit": "test", "subreddit_id": "t5_test", "score": 4, "ups": 4,
        "created": now() - 30, "created_utc": now() - 30, "edited": false,
        "body_html": format!("&lt;div class=\"md\"&gt;&lt;p&gt;Comment {id}: &amp;lt;b&amp;gt; stays text.&lt;/p&gt;&lt;/div&gt;"),
        "permalink": format!("/r/test/comments/{post}/post/{id}/"), "replies": "", "collapsed": is_orphan,
        "collapsed_reason": is_orphan.then_some("comment score below threshold"),
    } })
}

/// /api/info answers every name except those of "gone"; a batch with "broken"
/// fails.
fn reddit(sent: &Sent) -> Reply {
    Reply::json(match sent.url.path() {
        "/api/info.json" => {
            let names = sent.param("id");
            if names.split(',').any(|name| name == "t3_broken") {
                return Reply::new(503, "<html>unavailable</html>");
            }
            let found = names.split(',').rev().filter(|name| !name.ends_with("_gone"));
            let things = found.map(|name| match name.split_at(3) {
                ("t5_", _) => community(),
                ("t1_", id) => comment(id),
                (_, id) => post(id),
            });
            listing(&things.collect::<Vec<_>>())
        }
        "/r/test/hot.json" => listing(&[post("a"), post("b")]),
        "/r/test/about.json" => json!({ "data": community()["data"] }),
        "/comments/a.json" => json!([listing(&[post("a")]), listing(&[comment("c1")])]),
        path => panic!("nothing should ask for {path}"),
    })
}

async fn site() -> Site {
    let site = Site::start(&[], reddit).await;
    site.add_user("saver", false);
    site
}

/// With saving turned on, and these saved, the last the newest.
async fn site_with(saved: &[&str]) -> Site {
    let site = site().await;
    site.run("UPDATE users SET enableSaving = 1", []);
    for name in saved {
        save(&site, name).await;
    }
    site.web.forget();
    site
}

async fn page(site: &Site, route: &str) -> String {
    site.get(route).by(SAVER).await.html().to_string()
}

async fn post_name(site: &Site, route: &str, name: Value) -> Page {
    site.post_json(route, json!({ "id": name })).by(SAVER).await
}

async fn save(site: &Site, name: &str) {
    let page = post_name(site, "/save", json!(name)).await;
    assert_eq!((page.status, page.text()), (200, "Saved"));
}

async fn unsave(site: &Site, name: &str) {
    let page = post_name(site, "/unsave", json!(name)).await;
    assert_eq!((page.status, page.text()), (200, "Unsaved"));
}

fn saved_names(site: &Site) -> Vec<String> {
    site.texts("SELECT fullname FROM saved_things ORDER BY id")
}

/// Everything saveable has a desktop save link and a phone menu item: their
/// names and states in page order, once each.
fn controls(html: &str) -> Vec<String> {
    let control = regex::Regex::new(r#"data-save-name="([^"]+)" data-saved="([01])""#).unwrap();
    let mut controls: Vec<String> =
        control.captures_iter(html).map(|found| format!("{}:{}", &found[1], &found[2])).collect();
    controls.dedup();
    controls
}

#[tokio::test]
async fn saving_stays_off_until_the_reader_turns_it_on() {
    let site = site().await;
    let feed = page(&site, "/r/test").await;
    assert_has(&feed, "Post a");
    assert_lacks(&feed, r#"href="/saved"#);
    let discussion = page(&site, "/comments/a").await;
    assert_has(&discussion, "Comment c1");
    assert!(controls(&feed).is_empty() && controls(&discussion).is_empty());

    for route in ["/save", "/unsave"] {
        let refused = post_name(&site, route, json!("t3_a")).await;
        assert_eq!((refused.status, refused.text()), (403, "Saving is turned off"));
    }
    let saved = site.get("/saved").by(SAVER).await;
    assert_eq!(saved.redirect().1["message"], "saving-off");
    let note = "Saving is turned off. Turn it on in your preferences.";
    assert_has(&page(&site, "/dashboard?message=saving-off").await, note);
    let unchecked =
        r#"id="pref-enable-saving" name="enableSaving" value="1" aria-describedby="pref-enable-saving-help""#;
    assert_has(&page(&site, "/dashboard").await, unchecked);
    assert!(saved_names(&site).is_empty());
}

#[tokio::test]
async fn the_preference_adds_save_to_posts_and_comments_and_saved_to_the_account_links() {
    let site = site().await;
    // As the dashboard sends it, with comment folding left on.
    let fields = [("enableSaving", "1"), ("followRedditCollapse", "1")];
    assert_eq!(site.post("/update-preferences", &fields).by(SAVER).await.goes_to(), "/dashboard");
    assert_has(&page(&site, "/dashboard").await, r#"name="enableSaving" value="1" checked aria-describedby"#);

    let feed = page(&site, "/r/test?view=card").await;
    assert_eq!(controls(&feed), ["t3_a:0", "t3_b:0"]);
    assert_has(&feed, r#"data-save-label="save" data-saved-label="unsave" onclick="toggleSave(this)">save</button>"#);
    assert_has(&feed, r#"<span class="save-label">Save</span>"#);
    assert_matches(
        &feed,
        r#"<a class="account-link" href="/dashboard\?view=card">saver</a><span class="separator d-only" aria-hidden="true">\|</span><a class="d-only" href="/saved\?view=card">saved</a>"#,
    );
    // The phone account menu links the page too.
    assert_eq!(feed.matches(r#"href="/saved?view=card""#).count(), 2);
    assert_eq!(controls(&page(&site, "/comments/a").await), ["t3_a:0", "t1_c1:0"]);
}

#[tokio::test]
async fn saving_and_unsaving_answer_the_same_when_repeated() {
    let site = site_with(&["t3_a", "T3_A", "t1_c1", " t3_b "]).await;
    assert_eq!(saved_names(&site), ["t3_a", "t1_c1", "t3_b"]);
    let feed = page(&site, "/r/test").await;
    assert_eq!(controls(&feed), ["t3_a:1", "t3_b:1"]);
    assert_has(&feed, r#"<span class="save-label">Unsave</span>"#);
    assert_eq!(controls(&page(&site, "/comments/a").await), ["t3_a:1", "t1_c1:1"]);

    for _ in 0..2 {
        unsave(&site, "t3_b").await;
    }
    assert_eq!(saved_names(&site), ["t3_a", "t1_c1"]);
    assert_eq!(controls(&page(&site, "/r/test").await), ["t3_a:1", "t3_b:0"]);
}

#[tokio::test]
async fn only_a_posts_or_comments_fullname_can_be_saved() {
    let site = site_with(&["t3_a"]).await;
    let long = format!("t3_{}", "a".repeat(21));
    for name in ["a", "bad id", "t5_test", "t2_user", "t3_", &long, "t3_a/../b", ""].map(Value::from) {
        for route in ["/save", "/unsave"] {
            let page = post_name(&site, route, name.clone()).await;
            assert_eq!((page.status, page.text()), (400, "Invalid post or comment"), "{name}");
        }
    }
    for body in [json!({ "id": 42 }), json!({})] {
        assert_eq!(site.post_json("/save", body).by(SAVER).await.status, 400);
    }
    assert_eq!(saved_names(&site), ["t3_a"]);
}

#[tokio::test]
async fn the_saved_page_lists_the_newest_save_first_25_to_a_page() {
    let names: Vec<String> = (1..=25).map(|number| format!("t3_p{number}")).collect();
    let site =
        site_with(&[&["t3_a", "t1_c1"], &names.iter().map(String::as_str).collect::<Vec<_>>()[..]].concat()).await;

    let first = page(&site, "/saved").await;
    assert_eq!(controls(&first), names.iter().rev().map(|name| format!("{name}:1")).collect::<Vec<_>>());
    assert_has(&first, r#"<span class="rank d-only">1</span>"#);
    // The saves, then the community of the posts.
    let asked = site.web.sent();
    assert!(asked.iter().all(|sent| sent.url.path() == "/api/info.json"));
    assert_eq!((asked.len(), asked[1].param("id").as_str()), (2, "t5_test"));

    let next = crate::support::captures(&first, r#"href="(/saved\?[^"]+)""#).pop().unwrap().replace("&amp;", "&");
    assert_has(&next, "count=25");
    let second = page(&site, &next).await;
    assert_eq!(controls(&second), ["t1_c1:1", "t3_a:1"]);
    assert_has(&second, r#"<span class="rank d-only">27</span>"#);
    assert_lacks(&second, "view more:");

    // Unsaving on the first page doesn't move the second.
    unsave(&site, "t3_p25").await;
    assert_eq!(controls(&page(&site, &next).await), ["t1_c1:1", "t3_a:1"]);
}

#[tokio::test]
async fn a_saved_comment_shows_under_the_post_it_is_on_with_its_usual_buttons() {
    let site = site_with(&["t1_c1", "t3_p1", "t1_orphan"]).await;
    // Saved again after unsaving, c1 moves to the top.
    unsave(&site, "t1_c1").await;
    save(&site, "t1_c1").await;
    let html = page(&site, "/saved").await;
    assert_eq!(controls(&html), ["t1_c1:1", "t1_orphan:1", "t3_p1:1"]);

    // One request for the saves, one for the comments' posts and the posts'
    // community together.
    let asked = site.web.sent();
    let mut names: Vec<String> = asked[1].param("id").split(',').map(String::from).collect();
    names.sort();
    assert_eq!((asked.len(), names), (2, ["t3_a", "t3_gone", "t5_test"].map(String::from).to_vec()));
    for part in [
        r#"<a class="saved-comment-title" href="/comments/a?view=compact">Post a</a>"#,
        r#"<a class="saved-comment-title" href="/comments/gone?view=compact">a post</a>"#,
        "<p>Comment orphan: &lt;b&gt; stays text.</p>",
        r#"<a href="/comments/gone/comment/orphan">permalink</a>"#,
        r#"<a href="/comments/a/comment/c1">permalink</a>"#,
        // Folded by Reddit in its thread, a saved comment still shows open.
        r#"<details id="orphan" open>"#,
    ] {
        assert_has(&html, part);
    }
    assert_lacks(&html, "collapsed-reason");
}

#[tokio::test]
async fn what_reddit_no_longer_returns_keeps_its_place_and_can_be_unsaved() {
    let site = site_with(&["t1_c1", "t3_gone", "t1_gone"]).await;
    let html = page(&site, "/saved").await;
    assert_eq!(controls(&html), ["t1_gone:1", "t3_gone:1", "t1_c1:1"]);
    assert_lacks(&html, "/comments/gone/comment/gone");
    for part in [
        "Reddit no longer returns this saved comment.",
        "Reddit no longer returns this saved post.",
        r#"<a href="/comments/gone?view=compact">open it</a>"#,
    ] {
        assert_has(&html, part);
    }
    unsave(&site, "t3_gone").await;
    assert_eq!(saved_names(&site), ["t1_c1", "t1_gone"]);
}

#[tokio::test]
async fn reddit_refusing_the_saved_things_shows_the_feed_error() {
    let site = site_with(&["t3_broken"]).await;
    let page = site.get("/saved").by(SAVER).await;
    assert_eq!(page.status, 502);
    assert_has(page.text(), "Saved posts and comments unavailable");
    assert_has(page.text(), "Reddit couldn't load your saved posts and comments,");
}

#[tokio::test]
async fn saves_that_could_not_be_written_are_reported() {
    let site = site_with(&["t3_a"]).await;
    for (operation, route, name, message) in
        [("INSERT", "/save", "t3_unwritten", "Failed to save"), ("DELETE", "/unsave", "t3_a", "Failed to unsave")]
    {
        let _failing = site.failing(operation, "saved_things");
        let page = post_name(&site, route, json!(name)).await;
        assert_eq!((page.status, page.text()), (500, message));
    }
    assert_eq!(saved_names(&site), ["t3_a"]);
}

#[tokio::test]
async fn turning_saving_off_hides_what_was_saved_without_deleting_it() {
    let site = site_with(&["t3_a", "t1_c1"]).await;
    site.post("/update-preferences", &[]).by(SAVER).await;
    assert!(controls(&page(&site, "/r/test").await).is_empty());
    assert!(controls(&page(&site, "/comments/a").await).is_empty());
    assert_eq!(site.get("/saved").by(SAVER).await.status, 302);

    site.post("/update-preferences", &[("enableSaving", "1")]).by(SAVER).await;
    assert_eq!(controls(&page(&site, "/comments/a").await), ["t3_a:1", "t1_c1:1"]);
}

#[tokio::test]
async fn an_empty_saved_page_says_how_to_save() {
    let html = page(&site_with(&[]).await, "/saved").await;
    assert_has(&html, "Nothing saved yet. Save a post or comment and it shows up here.");
    assert!(controls(&html).is_empty());
}
