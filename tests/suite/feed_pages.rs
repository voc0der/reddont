//! Feeds and discussions as whole pages: comments, the header, paging and the
//! sidebar.
use crate::render::render;
use crate::support::{assert_has, assert_lacks, assert_matches, capture, captures, merge, now};
use serde_json::{Value, json};

fn user() -> Value {
    json!({
        "username": "reader", "themePreference": "res", "infiniteScroll": 1, "highResThumbnails": 1,
        "showNsfwThumbnails": 0,
    })
}

fn comment(id: &str, changes: Value, replies: &[Value]) -> Value {
    let data = json!({
        "id": id, "author": format!("author_{id}"), "ups": 3, "score": 3, "created": now() - 3600, "edited": false,
        "body_html": format!(r#"<div class="md"><p>body {id}</p></div>"#),
        "permalink": format!("/r/test/comments/post1/title/{id}/"),
        "replies": if replies.is_empty() { json!("") } else { json!({ "data": { "children": replies } }) },
    });
    json!({ "kind": "t1", "data": merge(data, changes) })
}

fn discussion_with(comments: &[Value], reader: Value, post: Value) -> String {
    let shown = json!({
        "id": "post1", "author": "op", "created": now() - 7200, "subreddit": "test", "title": "A post",
        "domain": "self.test", "is_self": true, "ups": 10, "score": 10, "num_comments": 4,
        "url": "https://www.reddit.com/r/test/comments/post1/a_post/", "permalink": "/r/test/comments/post1/a_post/",
    });
    render(
        "comments",
        json!({
            "data": { "post": merge(shown, post), "comments": comments },
            "isSubbed": false, "user": reader, "query": {}, "navSubscriptions": ["test", "Other"],
        }),
    )
}

fn discussion(comments: &[Value]) -> String {
    discussion_with(comments, user(), json!({}))
}

fn feed_with(query: Value, address: &str, changes: Value) -> String {
    let post = json!({ "data": {
        "id": "abc123", "author": "tester", "created": now() - 120, "subreddit": "test", "title": "A text post",
        "domain": "self.test", "is_self": true, "ups": 1, "num_comments": 0,
        "url": "https://www.reddit.com/r/test/comments/abc123/a/", "permalink": "/r/test/comments/abc123/a/",
    } });
    let locals = json!({
        "subreddit": "test", "posts": { "after": "t3_next", "posts": [post] }, "about": null, "recentOnly": false,
        "query": query, "user": user(), "isSubbed": false, "subscribedSubs": [], "currentUrl": address,
        "navSubscriptions": ["test", "Other"],
    });
    render("index", merge(locals, changes))
}

fn feed(query: Value, address: &str) -> String {
    feed_with(query, address, json!({}))
}

fn hot() -> Value {
    json!({ "sort": "hot", "view": "compact" })
}

#[test]
fn comments_badge_the_submitter_and_moderators_as_old_reddit_does() {
    let html = discussion(&[
        comment("c1", json!({ "is_submitter": true }), &[]),
        comment("c2", json!({ "distinguished": "moderator" }), &[]),
    ]);
    for part in [
        r#"class="author submitter""#,
        r#"<span class="submitter" title="submitter">S</span>"#,
        r#"class="author moderator""#,
        r#"<span class="moderator" title="moderator">M</span>"#,
    ] {
        assert_has(&html, part);
    }
}

#[test]
fn comments_that_were_edited_or_given_awards_are_marked() {
    let html = discussion(&[comment("c1", json!({ "edited": now() - 120, "gilded": 3 }), &[])]);
    assert_has(&html, "* (last edited 2 minutes ago)</span>");
    assert_has(&html, r#"<span class="m-comment-time">Edited 2m ago</span>"#);
    assert_has(&html, r#"<span class="gilded-stamp" title="gilded 3 times">★3</span>"#);
}

#[test]
fn a_discussion_says_how_many_readers_upvoted_the_post() {
    let html = discussion_with(&[], user(), json!({ "upvote_ratio": 0.974 }));
    assert_has(&html, r#"<span class="number">10</span> <span class="word">points</span> (97% upvoted)"#);
}

#[test]
fn every_descendant_counts_for_the_collapsed_tagline() {
    let grandchild = comment("c3", json!({ "parent_id": "t1_c2" }), &[]);
    let child = comment("c2", json!({ "parent_id": "t1_c1" }), &[grandchild]);
    let more = json!({ "kind": "more", "data": { "id": "m1", "count": 5, "parent_id": "t1_c1" } });
    let html = discussion(&[comment("c1", json!({}), &[child, more])]);
    assert_has(&html, r#"<span class="numchildren">(7 children)</span>"#);
}

/// As Reddit sends them for post 1xwv2xs on 2026-11-15. A permalinked comment
/// keeps the reason but comes back with collapsed: false.
fn low_score() -> Value {
    json!({
        "collapsed": true, "collapsed_reason": "comment score below threshold", "collapsed_reason_code": "LOW_SCORE",
        "score_hidden": true,
    })
}

#[test]
fn the_comments_reddit_folds_are_folded_with_its_reason_in_the_tagline() {
    let html = discussion(&[
        comment("c1", low_score(), &[comment("c2", json!({ "parent_id": "t1_c1" }), &[])]),
        comment("c3", merge(low_score(), json!({ "collapsed": false })), &[]),
        comment("c4", json!({}), &[]),
    ]);
    assert_has(&html, r#"<details id="c1">"#);
    for open in ["c2", "c3", "c4"] {
        assert_has(&html, &format!(r#"<details id="{open}" open>"#));
    }
    let reason = r#"<span class="collapsed-reason">comment score below threshold</span>"#;
    assert_eq!(html.matches(reason).count(), 1);
    assert_eq!(html.matches(r#"<span class="m-comment-collapsed-reason">"#).count(), 1);
}

#[test]
fn every_comment_is_open_when_the_reader_turns_folding_off() {
    let reader = merge(user(), json!({ "followRedditCollapse": 0 }));
    let html = discussion_with(&[comment("c1", low_score(), &[])], reader, json!({}));
    assert_has(&html, r#"<details id="c1" open>"#);
    assert_lacks(&html, "collapsed-reason");
}

#[test]
fn comments_link_the_permalink_parent_and_reddit_buttons() {
    let html = discussion(&[comment("c1", json!({}), &[comment("c2", json!({ "parent_id": "t1_c1" }), &[])])]);
    for part in [
        r##"<a href="/comments/post1/comment/c2">permalink</a>"##,
        r##"<a href="#c1">parent</a>"##,
        r##"<a href="https://www.reddit.com/r/test/comments/post1/title/c2/">reddit</a>"##,
        r##"onclick="toggleChildComments(this)""##,
    ] {
        assert_has(&html, part);
    }
}

#[test]
fn the_header_lists_subscriptions_and_marks_the_current_page() {
    let html = feed(json!({ "sort": "new", "view": "compact" }), "/r/test");
    for part in [
        r#"<a href="/r/Other?view=compact">Other</a>"#,
        r#"<a class="selected" href="/r/test?view=compact">test</a>"#,
        r#"<li class="selected"><a href="/r/test?sort=new&amp;view=compact">new</a></li>"#,
        r#"<a href="/r/test?sort=new&amp;view=card">show images</a>"#,
    ] {
        assert_has(&html, part);
    }
}

#[test]
fn the_my_subreddits_menu_lists_subscriptions_as_res_does() {
    let html = feed(hot(), "/r/test");
    for part in [
        r#"placeholder="Filter subreddits...""#,
        r#"<a class="sr-list-all" href="/subs?view=compact">View all »</a>"#,
        r#"<tr data-sub="other"><td><a href="/r/Other?view=compact">Other</a></td><td class="sr-visited">N/A</td></tr>"#,
    ] {
        assert_has(&html, part);
    }
    let without = feed_with(hot(), "/r/test", json!({ "navSubscriptions": [] }));
    assert_has(&without, r#"<td class="sr-list-empty" colspan="2">no subscriptions yet</td>"#);
}

#[test]
fn community_and_comment_pages_count_as_visits_but_not_home() {
    let visit = r#"<div class="d-only" id="sr-header-area" data-subreddit="test">"#;
    assert_has(&feed(hot(), "/r/test"), visit);
    assert_has(&discussion(&[]), visit);
    let home = feed_with(hot(), "/", json!({ "subreddit": "test+Other", "isHomePage": true }));
    assert_has(&home, r#"<div class="d-only" id="sr-header-area">"#);
    assert_has(&home, r#"data-subreddit="home""#);
}

fn range_menu(html: &str) -> String {
    capture(html, r#"(<div class="menuarea d-only">[\s\S]*?<div id="posts-container")"#)
}

#[test]
fn recent_feeds_offer_only_hour_day_and_week_ranges_and_default_to_week() {
    let top = json!({ "sort": "top", "view": "compact" });
    let html = feed_with(top, "/r/all", json!({ "subreddit": "all", "recentOnly": true }));
    let menu = range_menu(&html);
    assert_has(&menu, "<summary>past week</summary>");
    for range in ["hour", "day", "week"] {
        assert_has(&menu, &format!("&amp;t={range}"));
    }
    for range in ["month", "year", "all"] {
        assert_lacks(&menu, &format!("&amp;t={range}"));
        assert_lacks(&html, &format!("top {range}</a>"));
    }
    assert_has(&html, r#"href="/r/all?sort=controversial&amp;view=compact""#);
}

#[test]
fn communities_offer_historical_ranges_and_default_to_all_time() {
    let html = feed(json!({ "sort": "top", "view": "compact" }), "/r/test");
    let menu = range_menu(&html);
    assert_has(&menu, "<summary>all time</summary>");
    for range in ["hour", "day", "week", "month", "year", "all"] {
        assert_has(&menu, &format!("&amp;t={range}"));
    }
    for range in ["month", "year", "all"] {
        assert_has(&html, &format!("top {range}</a>"));
    }
}

#[test]
fn empty_filtered_pages_keep_a_manual_continuation_even_with_infinite_scroll() {
    let query = json!({ "sort": "hot", "t": "week", "view": "compact" });
    let empty = json!({ "recentOnly": true, "posts": { "posts": [], "after": "t3_next" } });
    let html = feed_with(query, "/r/test", empty);
    assert_has(&html, "No posts from the past week on this page.");
    assert_has(&html, r#"href="/r/test?sort=hot&amp;t=week&amp;view=compact&amp;after=t3_next&amp;count=0""#);
    assert_lacks(&html, r#"id="infinite-scroll-sentinel""#);
}

#[test]
fn the_post_count_carries_into_the_next_page_for_ranks() {
    let html = feed(json!({ "sort": "hot", "view": "compact", "count": "25" }), "/r/test");
    assert_has(&html, r#"<span class="rank d-only">26</span>"#);
    assert_has(&html, r#"data-count="25""#);
}

#[test]
fn request_values_stay_out_of_the_infinite_scroll_script() {
    let hostile = "hot';alert(1)//";
    let html = feed(json!({ "sort": hostile, "view": "compact" }), &format!("/r/test?sort={hostile}"));
    let scripts = captures(&html, r"(?s)<script>(.*?)</script>");
    assert!(!scripts.is_empty());
    for script in scripts {
        assert_lacks(&script, "alert(1)");
    }
    assert_has(&html, r#"data-sort="hot';alert(1)//""#);
}

fn about(changes: Value) -> Value {
    let about = json!({
        "display_name": "test", "subscribers": 1234567, "accounts_active": 4321,
        "created_utc": now() - 3 * 365 * 86400 - 3600, "public_description": "A place to test",
    });
    json!({ "about": merge(about, changes) })
}

#[test]
fn a_community_says_how_big_and_old_it_is_with_whos_there_now() {
    let html = feed_with(json!({ "sort": "hot" }), "/r/test", about(json!({})));
    for part in [
        r#"<span class="number">1,234,567</span> <span class="word">readers</span>"#,
        r#"<span class="number">4,321</span> <span class="word">users here now</span>"#,
        r#"<p class="titlebox-age">a community for 3 years</p>"#,
        "<dt>1.2M</dt><dd>Members</dd>",
        "<dt>4.3K</dt><dd>Online</dd>",
    ] {
        assert_has(&html, part);
    }
    assert_matches(&html, r#"<p class="m-about-created">Created [A-Z][a-z]{2} \d{1,2}, \d{4}</p>"#);
}

#[test]
fn a_community_shows_its_banner_or_its_color_without_a_usable_one() {
    let banner = |changes: Value| feed_with(json!({ "sort": "hot" }), "/r/test", about(changes));
    let image = banner(json!({ "banner_img": "https://b.thumbs.redditmedia.com/banner.png" }));
    assert_has(&image, "background-image:url(&quot;https://b.thumbs.redditmedia.com/banner.png&quot;)");
    let color = banner(json!({ "banner_img": "javascript:alert(1)", "key_color": "#0079d3" }));
    assert_has(&color, "background-color:#0079d3");
}

#[test]
fn the_sidebars_search_starts_limited_to_the_community_on_its_pages_only() {
    let html = feed(json!({ "sort": "hot" }), "/r/test");
    for part in [
        "limit my search to r/test",
        r#"name="restrict_sr" value="on" checked"#,
        r#"<input type="hidden" name="sr" value="test">"#,
        r#"<select name="sort">"#,
    ] {
        assert_has(&html, part);
    }
    let home = feed_with(json!({ "sort": "hot" }), "/", json!({ "isHomePage": true }));
    assert_lacks(&home, r#"name="restrict_sr""#);
    assert_has(&home, r#"name="include_over_18" value="on""#);
}

#[test]
fn comments_render_their_reddit_links_as_reddont_links() {
    let link =
        r#"<div class="md"><p><a href="https://www.reddit.com/r/test/comments/abc123/title/">a post</a></p></div>"#;
    let comments = [comment("def456", json!({ "body_html": link }), &[])];
    let html = render("comments_fragment", json!({ "comments": comments, "parent_id": "xyz789" }));
    assert_has(&html, r#"<a href="/comments/abc123">a post</a>"#);
}
