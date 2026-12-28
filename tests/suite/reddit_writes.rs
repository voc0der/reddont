//! Posting, commenting, voting, editing and deleting on Reddit.
use crate::reddit::{OWNER, READER, asked, credential, form, site, write_as, writes};
use crate::site::{CSRF, Page, Site};
use crate::support::{assert_has, assert_lacks, assert_matches, assert_no_match, map};
use serde_json::{Value, json};

type Fields = &'static [(&'static str, &'static str)];

const VOTE: (&str, Fields) = ("/reddit/vote", &[("id", "t3_post1"), ("dir", "1")]);
const SUBMIT: (&str, Fields) =
    ("/reddit/submit", &[("kind", "self"), ("sr", "test"), ("title", "A post"), ("text", "First line\nSecond line")]);
const REPLY: (&str, Fields) = ("/reddit/reply/post1/c1", &[("text", "A reply")]);
const POST_COMMENT: (&str, Fields) = ("/reddit/reply/post1", &[("text", "A comment")]);
const EDIT: (&str, Fields) = ("/reddit/edit/post1/c1", &[("text", "Edited text")]);
const DELETE: (&str, Fields) = ("/reddit/delete/post1/c1", &[]);
const ACTIONS: [(&str, Fields); 6] = [VOTE, SUBMIT, REPLY, POST_COMMENT, EDIT, DELETE];

fn token(name: &str) -> Value {
    json!({ "authorization": format!("Bearer {name}") })
}

fn cookie() -> Value {
    json!({ "cookie": "reddit_session=mine" })
}

/// An instance with its own app, where the owner shares a cookie: neither may
/// write. The reader writes with this credential.
async fn writing_as(headers: Value) -> Site {
    let site = read_only().await;
    write_as(&site, headers);
    site
}

async fn read_only() -> Site {
    let site = site(&[("USE_REDDIT_OAUTH", "true"), ("REDDIT_APP_ID", "instance-app-1")]).await;
    credential(&site, OWNER, json!({ "cookie": "reddit_session=donor" }));
    site.run("UPDATE users SET shareRedditCookie = 1 WHERE id = 1", []);
    site
}

async fn get(site: &Site, route: &str) -> Page {
    site.get(route).by(READER).await
}

async fn act(site: &Site, (route, fields): (&str, Fields)) -> Page {
    site.post(route, fields).by(READER).await
}

/// What the forms under a post or comment send.
async fn inline(site: &Site, route: &str, fields: &[(&str, &str)]) -> Page {
    site.post_inline(route, fields).by(READER).await
}

async fn assert_every_action(site: &Site, status: u16) {
    for action in ACTIONS {
        assert_eq!(act(site, action).await.status, status, "{}", action.0);
    }
}

/// Each request as its method, host and path.
fn calls(sent: &[crate::web::Sent]) -> Vec<String> {
    sent.iter().map(|sent| format!("{} {}{}", sent.method, sent.host(), sent.url.path())).collect()
}

#[tokio::test]
async fn read_only_starts_checked_and_rechecking_it_disables_every_action_at_once() {
    let site = read_only().await;
    assert!(site.user(READER).read_only);
    credential(&site, READER, token("mine"));
    let save = async |fields: &[(&str, &str)]| site.post("/update-preferences", fields).by(READER).await;
    assert_matches(get(&site, "/dashboard").await.html(), r#"id="pref-read-only"[^>]*checked"#);
    // A form from before there was the setting keeps it.
    save(&[("themePreference", "light")]).await;
    let page = get(&site, "/comments/post1").await;
    for part in ["data-vote-id=", r#"href="/reddit/"#, r#"action="/reddit/"#, "data-inline-reply", "/replies.js"] {
        assert_lacks(page.html(), part);
    }
    site.web.forget();
    assert_every_action(&site, 403).await;
    assert!(asked(&site).is_empty());

    save(&[("readOnly", "0")]).await;
    let page = get(&site, "/comments/post1").await;
    for part in [
        r#"href="/reddit/submit?sr=test""#,
        r#"href="/reddit/reply/post1/c1" data-inline-reply"#,
        r#"<form class="inline-reply post-comment" action="/reddit/reply/post1" method="post">"#,
        &format!(r#"<input type="hidden" name="_csrf" value="{CSRF}"><textarea name="text""#),
        r#"src="/replies.js?v="#,
        r#"data-vote-id="t3_post1""#,
        r#"data-vote-id="t1_c1""#,
    ] {
        assert_has(page.html(), part);
    }
    save(&[("readOnly", "0"), ("readOnly", "1")]).await;
    assert_every_action(&site, 403).await;
}

#[tokio::test]
async fn shared_credentials_apps_missing_sessions_and_a_wrong_csrf_token_cannot_write() {
    let site = writing_as(Value::Null).await;
    assert_every_action(&site, 403).await;
    site.run("UPDATE users SET redditOAuthAppId = 'personal-app' WHERE id = ?", [READER]);
    credential(&site, READER, json!({ "cookie": "tracking=123" }));
    assert_every_action(&site, 403).await;
    credential(&site, READER, token("mine"));
    for (route, fields) in ACTIONS {
        assert_eq!(site.post(route, fields).await.status, 302, "{route}");
        let forged = [fields, &[("_csrf", "mismatch")]].concat();
        assert_eq!(site.post(route, &forged).by(READER).await.status, 403, "{route}");
    }
    assert!(asked(&site).is_empty());
}

#[tokio::test]
async fn an_operator_can_enforce_read_only_even_for_accounts_that_write() {
    let site = site(&[("REDDONT_READ_ONLY", "true")]).await;
    write_as(&site, token("mine"));
    let dashboard = get(&site, "/dashboard").await;
    assert_matches(dashboard.html(), r#"id="pref-read-only"[^>]*checked[^>]*disabled"#);
    site.post("/update-preferences", &[("readOnly", "0")]).by(READER).await;
    assert_every_action(&site, 403).await;
    assert!(site.web.sent().is_empty());
}

#[tokio::test]
async fn posts_replies_and_votes_use_only_the_readers_credential_even_with_an_app_set_first() {
    let link: Fields = &[("kind", "link"), ("sr", "r/test"), ("title", "Link"), ("url", "https://example.org/")];
    for (headers, host, requests) in [
        (token("mine"), "oauth.reddit.com", 7),
        (json!({ "cookie": "reddit_session=mine", "authorization": "Bearer other" }), "old.reddit.com", 14),
    ] {
        let site = writing_as(headers.clone()).await;
        site.run("UPDATE users SET redditOAuthAppId = 'personal-app', redditAuthPrimary = 'oauth' WHERE id = 2", []);
        for (action, location) in [
            (SUBMIT, "/comments/newpost"),
            ((SUBMIT.0, link), "/comments/newpost"),
            (REPLY, "/comments/post1/comment/newreply"),
            (POST_COMMENT, "/comments/post1/comment/newreply"),
        ] {
            let page = act(&site, action).await;
            assert_eq!((page.status, page.goes_to()), (303, location));
        }
        for direction in ["1", "-1", "0"] {
            let page = site.post(VOTE.0, &[("id", "t1_c1"), ("dir", direction)]).by(READER).await;
            assert_eq!(page.status, 204);
        }

        let written = writes(&site);
        let paths: Vec<&str> = written.iter().map(|sent| sent.url.path()).collect();
        let (submit, comment, vote) = ("/api/submit", "/api/comment", "/api/vote");
        assert_eq!(paths, [submit, submit, comment, comment, vote, vote, vote]);
        let sent_with = |fields: Fields| map(&[fields, &[("api_type", "json"), ("raw_json", "1")]].concat());
        assert_eq!(form(&written[0]), sent_with(SUBMIT.1));
        let mut expected = sent_with(link);
        expected.insert("sr".into(), "test".into());
        assert_eq!(form(&written[1]), expected);
        // A comment on the post itself answers the post.
        for (sent, name, text) in [(&written[2], "t1_c1", "A reply"), (&written[3], "t3_post1", "A comment")] {
            assert_eq!((form(sent)["thing_id"].as_str(), form(sent)["text"].as_str()), (name, text));
        }
        let votes: Vec<_> =
            written[4..].iter().map(|sent| (form(sent)["id"].clone(), form(sent)["dir"].clone())).collect();
        assert_eq!(votes, ["1", "-1", "0"].map(|direction| ("t1_c1".to_string(), direction.to_string())));

        assert_eq!(asked(&site).len(), requests);
        for sent in asked(&site) {
            assert!(!sent.follows_redirects);
            assert_eq!((sent.host(), sent.header("cookie")), (host, headers["cookie"].as_str()));
            assert_eq!(sent.header("authorization"), (host == "oauth.reddit.com").then_some("Bearer mine"));
            if host == "old.reddit.com" && sent.method == "POST" {
                assert_eq!(sent.header("x-modhash"), Some("fixture-modhash"));
            }
        }
    }
}

#[tokio::test]
async fn invalid_input_never_reaches_reddit() {
    let site = writing_as(token("mine")).await;
    let (long, title) = ("x".repeat(10001), ("title", "A post"));
    for (route, fields) in [
        (VOTE.0, vec![("id", "t2_user"), ("dir", "1")]),
        (VOTE.0, vec![("id", "t1_valid"), ("dir", "2")]),
        (SUBMIT.0, vec![("kind", "self"), ("sr", "one+two"), title]),
        (SUBMIT.0, vec![("kind", "self"), ("sr", "test"), ("title", "  ")]),
        (SUBMIT.0, vec![("kind", "link"), ("sr", "test"), title, ("url", "ftp://example.org")]),
        (SUBMIT.0, vec![("kind", "video"), ("sr", "test"), title]),
        (REPLY.0, vec![("text", "   ")]),
        ("/reddit/reply/post1/t3_wrong", vec![("text", "A reply")]),
        (POST_COMMENT.0, vec![("text", "   ")]),
        (POST_COMMENT.0, vec![("text", &long)]),
        ("/reddit/reply/t3_post1", vec![("text", "A comment")]),
        ("/reddit/delete/post1/t1_c1", vec![]),
    ] {
        assert_eq!(site.post(route, &fields).by(READER).await.status, 400, "{route}");
    }
    assert!(asked(&site).is_empty());
}

#[tokio::test]
async fn failed_submissions_keep_their_draft_and_are_never_retried() {
    let site = writing_as(Value::Null).await;
    for (name, status) in
        [("expired", 403), ("redirect", 502), ("limited", 422), ("unavailable", 502), ("unexpected", 502)]
    {
        credential(&site, READER, token(name));
        for action in ACTIONS {
            site.web.forget();
            let page = act(&site, action).await;
            assert_eq!(page.status, status, "{name} {}", action.0);
            if let Some((_, text)) = action.1.iter().find(|(name, _)| *name == "text") {
                assert_has(page.text(), text);
            }
            assert_eq!(asked(&site).len(), 1, "{name} {}", action.0);
        }
    }
    site.web.forget();
    credential(&site, READER, json!({ "cookie": "reddit_session=expired" }));
    assert_eq!(act(&site, SUBMIT).await.status, 403);
    assert_eq!(calls(&asked(&site)), ["GET old.reddit.com/api/me.json"]);
}

#[tokio::test]
async fn a_reply_from_the_form_under_its_comment_comes_back_ready_to_nest_there() {
    let site = writing_as(token("mine")).await;
    let html = async |text: &str, depth: &str| {
        let posted = inline(&site, REPLY.0, &[("text", text), ("depth", depth)]).await;
        assert_eq!(posted.status, 200);
        posted.json()["html"].as_str().unwrap().to_string()
    };
    let nested = html("<script>alert(1)</script> & more", "1").await;
    assert_matches(&nested, r#"<div class="comment\s+alt"><details id="newreply" open"#);
    assert_has(&nested, "<p>&lt;script&gt;alert(1)&lt;/script&gt; &amp; more</p>");
    assert_lacks(&nested, "<script");
    // Reddit counts its author's upvote, and the reply can be answered in turn.
    assert_matches(&nested, r#"<button[^>]*data-vote-id="t1_newreply" value="1"[^>]*aria-pressed="true""#);
    assert_has(&nested, r#"href="/reddit/reply/post1/newreply" data-inline-reply"#);
    assert_has(&nested, r##"<a href="#c1">parent</a>"##);
    assert_eq!(calls(&asked(&site)), ["POST oauth.reddit.com/api/comment"]);
    assert_eq!(form(&writes(&site)[0])["thing_id"], "t1_c1");

    assert_matches(&html("Deeper", "2").await, r#"<div class="comment"><details id="newreply""#);
    assert_matches(&html("legacy", "x").await, r#"(?s)<div class="comment\s+alt">.*<p>legacy</p>"#);
    // Without the comment itself, the reader goes to its thread instead.
    let bare = inline(&site, REPLY.0, &[("text", "bare")]).await;
    assert_eq!(bare.json(), json!({ "location": "/comments/post1/comment/newreply" }));
}

#[tokio::test]
async fn a_reply_that_fails_stays_with_its_form() {
    let site = writing_as(token("limited")).await;
    let empty = inline(&site, REPLY.0, &[("text", "   ")]).await;
    assert_eq!(empty.status, 400);
    assert_eq!(empty.json(), json!({ "error": "Enter a reply of up to 10,000 characters." }));
    let empty = inline(&site, POST_COMMENT.0, &[("text", " ")]).await;
    assert_eq!(empty.status, 400);
    assert_eq!(empty.json(), json!({ "error": "Enter a comment of up to 10,000 characters." }));
    assert!(asked(&site).is_empty());

    let limited = inline(&site, REPLY.0, &[("text", "Too soon")]).await;
    assert_eq!(limited.status, 422);
    assert_eq!(limited.json(), json!({ "error": "Reddit declined the action (RATELIMIT)." }));
    assert_eq!(asked(&site).len(), 1);
}

#[tokio::test]
async fn a_reply_with_a_session_cookie_is_read_back_from_old_reddit() {
    let site = writing_as(cookie()).await;
    let posted = inline(&site, REPLY.0, &[("text", "<b>bold</b> & more"), ("depth", "1")]).await;
    let body = posted.json();
    let html = body["html"].as_str().unwrap();
    assert_matches(html, r#"<div class="comment\s+alt"><details id="newreply" open"#);
    assert_has(html, "<p>&lt;b&gt;bold&lt;/b&gt; &amp; more</p>");
    assert_matches(html, r#"<button[^>]*data-vote-id="t1_newreply" value="1"[^>]*aria-pressed="true""#);
    let sent = asked(&site);
    let expected =
        ["GET old.reddit.com/api/me.json", "POST old.reddit.com/api/comment", "GET old.reddit.com/api/info.api"];
    assert_eq!(calls(&sent), expected);
    assert_eq!((sent[2].follows_redirects, sent[2].header("cookie")), (false, Some("reddit_session=mine")));

    // The reply is posted either way. Until old reddit lists it, or while it
    // refuses the read, the reader goes to its thread.
    for text in ["unlisted", "blocked"] {
        let page = inline(&site, REPLY.0, &[("text", text)]).await;
        assert_eq!(page.status, 200);
        assert_eq!(page.json(), json!({ "location": "/comments/post1/comment/newreply" }));
    }
}

#[tokio::test]
async fn a_comment_on_the_post_itself_comes_back_ready_to_lead_the_others() {
    for headers in [token("mine"), cookie()] {
        let site = writing_as(headers).await;
        // The depth a client sends doesn't matter: a comment on the post is top level.
        let fields = [("text", "<i>First</i> & foremost"), ("depth", "3")];
        let body = inline(&site, POST_COMMENT.0, &fields).await.json();
        let html = body["html"].as_str().unwrap();
        assert_matches(html, r#"<div class="comment first\s*"><details id="newreply" open"#);
        assert_has(html, "<p>&lt;i&gt;First&lt;/i&gt; &amp; foremost</p>");
        assert_matches(html, r#"<button[^>]*data-vote-id="t1_newreply" value="1"[^>]*aria-pressed="true""#);
        assert_has(html, r#"href="/reddit/reply/post1/newreply" data-inline-reply"#);
        // It answers the post, so it has no parent comment to link to.
        assert_lacks(html, ">parent</a>");
        let comments = writes(&site);
        assert_eq!((comments.len(), form(&comments[0])["thing_id"].as_str()), (1, "t3_post1"));
    }
}

#[tokio::test]
async fn without_scripts_a_refused_comment_keeps_its_text_on_a_page_of_its_own() {
    let site = writing_as(token("limited")).await;
    let refused = act(&site, POST_COMMENT).await;
    assert_eq!(refused.status, 422);
    for part in [
        "<h1>Comment on post</h1>",
        r#"<a href="/comments/post1">View post</a>"#,
        r#"action="/reddit/reply/post1""#,
        ">A comment</textarea>",
    ] {
        assert_has(refused.text(), part);
    }
    assert_lacks(refused.text(), r#"name="title""#);
}

#[tokio::test]
async fn locked_and_archived_discussions_show_no_comment_form() {
    let site = writing_as(token("mine")).await;
    for closed in ["locked1", "archived1"] {
        let page = get(&site, &format!("/comments/{closed}")).await;
        assert_has(page.html(), r#"src="/replies.js?v="#);
        assert_lacks(page.html(), "post-comment");
        assert_lacks(page.html(), &format!(r#"action="/reddit/reply/{closed}""#));
    }
}

#[tokio::test]
async fn the_readers_own_posts_and_comments_offer_edit_and_delete() {
    let site = writing_as(token("own")).await;
    let own_action = |action: &str, name: &str| {
        format!(
            r#"<li class="own-action"><a href="/reddit/{action}/{name}" data-inline-{action}[^>]*>{action}</a></li>"#
        )
    };
    let page = get(&site, "/comments/post1").await;
    assert_has(page.html(), r#"src="/edits.js?v="#);
    // The comment is the account's, and its source starts the edit form,
    // decoded once: the page escapes it again.
    assert_matches(page.html(), &own_action("edit", "post1/c1"));
    assert_matches(page.html(), &own_action("delete", "post1/c1"));
    assert_has(page.html(), r#"<a class="m-menu-item own-action" href="/reddit/edit/post1/c1" data-inline-edit"#);
    assert_has(page.html(), r#"<template class="edit-source">Fixture comment &amp; source</template>"#);
    // The post is someone else's.
    assert_lacks(page.html(), r#"href="/reddit/edit/post1""#);
    assert_lacks(page.html(), r#"href="/reddit/delete/post1""#);

    let own = get(&site, "/comments/mine1").await;
    assert_matches(own.html(), &own_action("edit", "mine1"));
    assert_matches(own.html(), &own_action("delete", "mine1"));
    assert_has(own.html(), r#"<template class="edit-source">Original &lt;text&gt;</template>"#);
    // Reddit is asked once for the account, beside the first page's read.
    let lookups = |path: &str| -> Vec<_> { asked(&site).into_iter().filter(|sent| sent.url.path() == path).collect() };
    let asked = lookups("/api/v1/me");
    assert_eq!((asked.len(), asked[0].host()), (1, "oauth.reddit.com"));
    assert_eq!((asked[0].follows_redirects, asked[0].header("authorization")), (false, Some("Bearer own")));

    // A cookie asks old reddit, as writes do for their modhash.
    credential(&site, READER, json!({ "cookie": "reddit_session=own" }));
    assert_has(get(&site, "/comments/post1").await.html(), r#"href="/reddit/edit/post1/c1""#);
    assert_eq!(calls(&lookups("/api/me.json")), ["GET old.reddit.com/api/me.json"]);

    // Without an answer, the page shows no one's edit links.
    credential(&site, READER, token("expired"));
    assert_lacks(get(&site, "/comments/post1").await.html(), "data-inline-edit");
}

#[tokio::test]
async fn an_edit_saves_the_new_text_and_shows_reddits_html_in_place() {
    let site = writing_as(token("mine")).await;
    let edited = inline(&site, EDIT.0, &[("text", "<b>New</b> & improved")]).await;
    let html = "<div class=\"md\"><p>&lt;b&gt;New&lt;/b&gt; &amp; improved</p>\n</div>";
    assert_eq!(edited.json(), json!({ "html": html, "text": "<b>New</b> & improved" }));
    let sent = asked(&site);
    assert_eq!(calls(&sent), ["POST oauth.reddit.com/api/editusertext"]);
    assert!(!sent[0].follows_redirects);
    let expected = [("thing_id", "t1_c1"), ("text", "<b>New</b> & improved"), ("api_type", "json"), ("raw_json", "1")];
    assert_eq!(form(&sent[0]), map(&expected));

    // A post's text can be emptied; a comment's can't.
    let emptied = inline(&site, "/reddit/edit/mine1", &[("text", "")]).await;
    assert_eq!(emptied.json(), json!({ "html": "", "text": "" }));
    assert_eq!(form(writes(&site).last().unwrap())["thing_id"], "t3_mine1");
    site.web.forget();
    for (route, text) in [
        (EDIT.0, "  "),
        (EDIT.0, &"x".repeat(10001)),
        ("/reddit/edit/mine1", &"x".repeat(40001)),
        ("/reddit/edit/post1/t1_c1", "Edited"),
    ] {
        assert_eq!(inline(&site, route, &[("text", text)]).await.status, 400);
    }
    assert!(asked(&site).is_empty());

    // Old reddit sends its own markup, so the edit is read back to show.
    credential(&site, READER, cookie());
    let edited = inline(&site, EDIT.0, &[("text", "Cookie <i>edit</i>")]).await;
    assert_eq!(edited.json()["html"], "<div class=\"md\"><p>Cookie &lt;i&gt;edit&lt;/i&gt;</p>\n</div>");
    let expected =
        ["GET old.reddit.com/api/me.json", "POST old.reddit.com/api/editusertext", "GET old.reddit.com/api/info.api"];
    assert_eq!(calls(&asked(&site)), expected);
}

#[tokio::test]
async fn without_scripts_an_edit_goes_on_to_the_thread_or_keeps_a_refused_text() {
    let site = writing_as(token("mine")).await;
    let plain = act(&site, EDIT).await;
    assert_eq!((plain.status, plain.goes_to()), (303, "/comments/post1/comment/c1"));
    let post = site.post("/reddit/edit/mine1", &[("text", "Body")]).by(READER).await;
    assert_eq!(post.goes_to(), "/comments/mine1");

    credential(&site, READER, token("limited"));
    let limited = inline(&site, EDIT.0, &[("text", "Too soon")]).await;
    assert_eq!(limited.status, 422);
    assert_eq!(limited.json(), json!({ "error": "Reddit declined the action (RATELIMIT)." }));
    let refused = site.post(EDIT.0, &[("text", "Kept <text>")]).by(READER).await;
    assert_eq!(refused.status, 422);
    for part in ["<h1>Edit comment</h1>", r#"action="/reddit/edit/post1/c1""#, ">Kept &lt;text&gt;</textarea>"] {
        assert_has(refused.text(), part);
    }
}

#[tokio::test]
async fn without_scripts_edit_opens_the_text_as_reddit_has_it_and_delete_asks_first() {
    let site = writing_as(token("mine")).await;
    site.post(EDIT.0, &[("text", "Saved & <kept>")]).by(READER).await;
    let page = get(&site, EDIT.0).await;
    for part in [
        "<h1>Edit comment</h1>",
        r#"<a href="/comments/post1/comment/c1">View comment</a>"#,
        r#"<textarea id="post-body" name="text" rows="6" maxlength="10000" required>Saved &amp; &lt;kept&gt;</textarea>"#,
    ] {
        assert_has(page.html(), part);
    }
    let sent = asked(&site).into_iter().find(|sent| sent.url.path() == "/api/info").unwrap();
    assert_eq!(sent.host(), "oauth.reddit.com");
    assert_eq!(sent.header("authorization"), Some("Bearer mine"));
    // A post's text isn't required.
    let post = get(&site, "/reddit/edit/mine1").await;
    assert_matches(post.html(), r#"(?s)<h1>Edit post</h1>.*maxlength="40000">"#);

    let confirm = get(&site, DELETE.0).await;
    for part in [
        "<h1>Delete comment</h1>",
        "Delete this comment on Reddit? This cannot be undone.",
        r#"<form class="reddit-composer" action="/reddit/delete/post1/c1" method="post">"#,
        r#"<button class="danger-btn" type="submit">Delete comment</button>"#,
    ] {
        assert_has(confirm.html(), part);
    }
    assert_has(get(&site, "/reddit/delete/mine1").await.html(), r#"action="/reddit/delete/mine1""#);
}

#[tokio::test]
async fn without_scripts_new_posts_and_replies_start_on_pages_of_their_own() {
    let site = writing_as(token("mine")).await;
    let composer = get(&site, "/reddit/submit?sr=test").await;
    assert_matches(composer.html(), r#"<input[^>]*name="sr"[^>]*value="test""#);
    assert_has(composer.html(), r#"action="/reddit/submit""#);
    assert_matches(get(&site, "/reddit/submit").await.html(), r#"<input[^>]*name="sr"[^>]*value="""#);
    let reply = get(&site, REPLY.0).await;
    assert_has(reply.html(), r#"action="/reddit/reply/post1/c1""#);
    assert_has(reply.html(), r#"name="text""#);
    assert_no_match(reply.html(), r#"name="title""#);
    assert_eq!(get(&site, "/reddit/nowhere").await.status, 404);
}

#[tokio::test]
async fn edit_says_why_it_cannot_show_a_text_to_change() {
    let site = writing_as(token("mine")).await;
    for (route, status, reason) in [
        ("/reddit/edit/link1", 400, "Only comments and text posts can be edited."),
        ("/reddit/edit/post1/gone", 502, "Reddit did not return this. Try again later."),
    ] {
        let page = get(&site, route).await;
        assert_eq!(page.status, status, "{route}");
        assert_has(page.text(), reason);
    }
}

#[tokio::test]
async fn delete_asks_reddit_once_and_reports_its_answer() {
    for (headers, host) in [(token("mine"), "oauth.reddit.com"), (cookie(), "old.reddit.com")] {
        let site = writing_as(headers).await;
        assert_eq!(inline(&site, DELETE.0, &[]).await.json(), json!({ "deleted": true }));
        let plain = site.post("/reddit/delete/mine1", &[]).by(READER).await;
        assert_eq!((plain.status, plain.goes_to()), (303, "/comments/mine1"));
        assert_eq!(calls(&writes(&site)), [(); 2].map(|()| format!("POST {host}/api/del")));
        assert_eq!(
            writes(&site).iter().map(|sent| form(sent)["id"].clone()).collect::<Vec<_>>(),
            ["t1_c1", "t3_mine1"]
        );
    }
    let site = writing_as(token("expired")).await;
    let expired = inline(&site, DELETE.0, &[]).await;
    assert_eq!(expired.status, 403);
    let error = "Reddit denied this action. Check your credential and permissions.";
    assert_eq!(expired.json(), json!({ "error": error }));
    credential(&site, READER, token("unexpected"));
    let unconfirmed = act(&site, DELETE).await;
    assert_eq!(unconfirmed.status, 502);
    assert_has(unconfirmed.text(), "Reddit did not confirm the action.");
}
