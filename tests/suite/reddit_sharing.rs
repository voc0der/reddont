//! Whose Reddit credential each request goes out with: the reader's own, one
//! another account shares, or the instance's OAuth app.
use crate::reddit::{OWNER, READER, SECOND_OWNER, asked, credential, site};
use crate::site::{Page, Site};
use crate::support::{assert_has, assert_lacks, assert_matches, assert_no_match, capture};
use serde_json::{Value, json};
use std::collections::BTreeSet;

async fn get(site: &Site, route: &str) -> Page {
    site.get(route).by(READER).await
}

async fn save(site: &Site, id: i64, fields: &[(&str, &str)]) -> Page {
    site.post("/update-preferences", fields).by(id).await
}

fn share_cookie(site: &Site, id: i64, headers: Value) {
    credential(site, id, headers);
    site.run("UPDATE users SET shareRedditCookie = 1 WHERE id = ?", [id]);
}

/// `primary` is what the account tries first: "cookie" or "oauth".
fn oauth_app(site: &Site, id: i64, app: &str, is_shared: bool, primary: &str) {
    let sql = "UPDATE users SET redditOAuthAppId = ?, shareRedditOAuth = ?, redditAuthPrimary = ? WHERE id = ?";
    site.run(sql, (app, is_shared, primary, id));
}

/// What reddont asked Reddit, as "host credential".
fn credentials(site: &Site) -> Vec<String> {
    let asked = asked(site).into_iter();
    asked
        .map(|sent| {
            let credential = sent.header("cookie").or(sent.header("authorization")).unwrap_or("signed out");
            format!("{} {credential}", sent.host())
        })
        .collect()
}

/// The credentials a feed's page was asked for with, in order, forgetting them.
async fn tried(site: &Site, community: &str, status: u16) -> Vec<String> {
    site.web.forget();
    assert_eq!(get(site, &format!("/r/{community}")).await.status, status);
    let feed = format!("/r/{community}/hot");
    let tried = asked(site).into_iter().filter(|sent| sent.url.path().trim_end_matches('/') == feed);
    tried
        .map(|sent| {
            format!(
                "{} {}",
                sent.host(),
                sent.header("cookie").or(sent.header("authorization")).unwrap_or("signed out")
            )
        })
        .collect()
}

#[tokio::test]
async fn feeds_without_authentication_link_to_its_settings() {
    let site = site(&[]).await;
    for route in ["/", "/r/all", "/r/test+other?sort=new"] {
        let page = get(&site, route).await;
        assert_eq!(page.status, 502);
        for part in [
            "Feed unavailable",
            "Add Reddit authentication",
            r#"href="/dashboard#reddit-authentication""#,
            &format!(r#"href="{route}""#),
        ] {
            assert_has(page.text(), part);
        }
    }
    // An empty community isn't one that failed.
    assert_lacks(get(&site, "/r/empty").await.html(), "Feed unavailable");
}

#[tokio::test]
async fn a_feed_that_fails_with_a_credential_does_not_say_there_is_none() {
    let site = site(&[]).await;
    credential(&site, READER, json!({ "authorization": "Bearer personal" }));
    let own = get(&site, "/r/broken").await;
    credential(&site, READER, Value::Null);
    share_cookie(&site, OWNER, json!({ "cookie": "reddit_session=shared-secret" }));
    let shared = get(&site, "/r/broken").await;
    for page in [own, shared] {
        assert_eq!(page.status, 502);
        assert_has(page.text(), "Check Reddit authentication");
        assert_lacks(page.text(), "no Reddit authentication");
        assert_lacks(page.text(), "shared-secret");
    }
}

#[tokio::test]
async fn a_failed_page_of_infinite_scroll_says_what_to_do_with_a_safe_retry_link() {
    let site = site(&[]).await;
    let page = get(&site, "/api/r/home/posts?after=t3_next&currentUrl=%2Fr%2Ftest%3Fsort%3Dnew").await;
    let body = page.json();
    assert_eq!((page.status, &body["error"], &body["after"]), (502, &json!("upstream_error"), &Value::Null));
    assert_has(body["html"].as_str().unwrap(), "Add Reddit authentication");
    assert_has(body["html"].as_str().unwrap(), r#"href="/r/test?sort=new""#);
    let unsafe_link = get(&site, "/api/r/test/posts?currentUrl=//example.com").await;
    assert_lacks(unsafe_link.text(), "example.com");
}

#[tokio::test]
async fn a_cookie_is_used_for_others_only_once_its_owner_shares_it() {
    let site = site(&[]).await;
    credential(&site, OWNER, json!({ "cookie": "reddit_session=private-secret" }));
    assert!(!site.user(OWNER).share_reddit_cookie);
    assert_eq!(get(&site, "/r/test").await.status, 502);
    assert!(asked(&site).iter().all(|sent| sent.header("cookie").is_none()));
}

#[tokio::test]
async fn a_shared_cookie_serves_every_page_and_the_api_without_showing() {
    let site = site(&[]).await;
    share_cookie(
        &site,
        OWNER,
        json!({ "cookie": "reddit_session=shared-secret", "authorization": "Bearer private-token" }),
    );
    let mut pages = Vec::new();
    for route in ["/", "/r/test", "/api/r/test/posts", "/comments/post1", "/post-search?q=test"] {
        pages.push(get(&site, route).await);
    }
    pages.push(site.get("/api/v1/r/test/new.json").header("x-api-key", "reddont_reader").await);
    for page in pages {
        assert_lacks(page.html(), "shared-secret");
        assert_lacks(page.html(), "private-token");
    }
    for sent in asked(&site) {
        assert_eq!(sent.header("cookie"), Some("reddit_session=shared-secret"));
        assert_eq!(sent.header("authorization"), None);
    }
    let dashboard = get(&site, "/dashboard").await;
    assert_has(dashboard.html(), "Requests use a cookie another user shares.");
    assert_lacks(dashboard.html(), "shared-secret");
}

#[tokio::test]
async fn a_readers_own_credential_goes_ahead_of_shared_cookies_even_when_it_is_unusable() {
    let site = site(&[]).await;
    share_cookie(&site, OWNER, json!({ "cookie": "reddit_session=shared-secret" }));
    for (own, expected) in [
        (json!({ "cookie": "reddit_session=personal" }), "old.reddit.com reddit_session=personal"),
        (json!({ "authorization": "Bearer personal" }), "oauth.reddit.com Bearer personal"),
    ] {
        credential(&site, READER, own);
        assert_eq!(tried(&site, "test", 200).await, [expected]);
        assert!(credentials(&site).iter().all(|used| used == expected));
    }
    credential(&site, READER, json!({ "cookie": "invalid" }));
    site.web.forget();
    assert_eq!(get(&site, "/r/test").await.status, 502);
    assert!(asked(&site).iter().all(|sent| sent.header("cookie").is_none()));
}

#[tokio::test]
async fn unusable_shared_cookies_are_skipped_and_the_first_account_goes_first() {
    let site = site(&[]).await;
    share_cookie(&site, SECOND_OWNER, json!({ "cookie": "reddit_session=second" }));
    for (first, expected) in [
        (Value::Null, "second"),
        (json!({ "authorization": "Bearer token" }), "second"),
        (json!({ "cookie": "invalid" }), "second"),
        (json!({ "cookie": "reddit_session=first" }), "first"),
    ] {
        share_cookie(&site, OWNER, first);
        assert_eq!(tried(&site, "test", 200).await, [format!("old.reddit.com reddit_session={expected}")]);
    }
}

#[tokio::test]
async fn anonymous_visitors_get_nothing_from_a_shared_cookie() {
    let site = site(&[]).await;
    share_cookie(&site, OWNER, json!({ "cookie": "reddit_session=shared-secret" }));
    assert!(site.get("/r/test").await.goes_to().starts_with("/login?"));
    assert!(site.web.sent().is_empty());
}

#[tokio::test]
async fn the_sharing_checkbox_works_at_once_and_keeps_a_credential_left_blank() {
    let site = site(&[]).await;
    let is_checked = r#"id="share-reddit-cookie"[^>]*checked"#;
    let cookie = "reddit_session=shared-secret";
    let fields = [("redditAuthCredential", cookie), ("redditAuthType", "cookie"), ("shareRedditCookie", "1")];
    assert_eq!(save(&site, OWNER, &fields).await.status, 302);
    assert_eq!(get(&site, "/r/test").await.status, 200);
    let dashboard = site.get("/dashboard").by(OWNER).await;
    assert_matches(dashboard.html(), is_checked);
    assert_lacks(dashboard.html(), "shared-secret");

    save(&site, OWNER, &[("shareRedditCookie", "1"), ("redditAuthCredential", "")]).await;
    assert_eq!(get(&site, "/r/test").await.status, 200);
    save(&site, OWNER, &[]).await;
    assert_eq!(get(&site, "/r/test").await.status, 502);
    assert_eq!(site.get("/r/test").by(OWNER).await.status, 200);
    assert_no_match(site.get("/dashboard").by(OWNER).await.html(), is_checked);
}

#[tokio::test]
async fn clearing_a_credential_or_replacing_it_with_a_token_stops_sharing() {
    let site = site(&[]).await;
    for fields in [
        vec![("shareRedditCookie", "1"), ("clearRedditAuth", "1")],
        vec![("shareRedditCookie", "1"), ("redditAuthCredential", "Bearer replacement"), ("redditAuthType", "bearer")],
    ] {
        share_cookie(&site, OWNER, json!({ "cookie": "reddit_session=shared-secret" }));
        save(&site, OWNER, &fields).await;
        assert!(!site.user(OWNER).share_reddit_cookie);
        assert_eq!(get(&site, "/r/test").await.status, 502);
    }
}

#[tokio::test]
async fn an_oauth_app_is_saved_kept_when_left_blank_and_cleared() {
    let site = site(&[]).await;
    assert_eq!(save(&site, READER, &[("redditOAuthAppId", " own-app-id-1 ")]).await.goes_to(), "/dashboard");
    let app = || site.user(READER).reddit_oauth_app_id;
    assert_eq!(app().as_deref(), Some("own-app-id-1"));
    assert_eq!(tried(&site, "test", 200).await, ["oauth.reddit.com Bearer token-for-own-app-id-1"]);

    let dashboard = get(&site, "/dashboard").await;
    assert_has(dashboard.html(), "app ID ending in id-1");
    assert_lacks(dashboard.html(), "own-app-id-1");
    save(&site, READER, &[("redditOAuthAppId", "")]).await;
    assert_eq!(app().as_deref(), Some("own-app-id-1"));
    save(&site, READER, &[("clearRedditOAuth", "1")]).await;
    assert_eq!(app(), None);
    assert_eq!(get(&site, "/r/test").await.status, 502);
}

#[tokio::test]
async fn an_invalid_app_id_is_rejected_and_one_reddit_refuses_is_warned_about() {
    let site = site(&[]).await;
    let page = save(&site, READER, &[("redditOAuthAppId", "not an app id")]).await;
    assert_eq!(page.goes_to(), "/dashboard?message=reddit-app-id-invalid");
    assert_eq!(site.user(READER).reddit_oauth_app_id, None);

    let page = save(&site, READER, &[("redditOAuthAppId", "app-id-refused")]).await;
    assert_eq!(page.goes_to(), "/dashboard?message=reddit-app-no-token");
    assert_eq!(site.user(READER).reddit_oauth_app_id.as_deref(), Some("app-id-refused"));
    assert!(tried(&site, "test", 502).await.is_empty());
}

#[tokio::test]
async fn the_way_chosen_to_go_first_does_and_the_other_follows_when_reddit_refuses() {
    let site = site(&[]).await;
    let (cookie, app) = ("old.reddit.com reddit_session=own", "oauth.reddit.com Bearer token-for-own-app-id-2");
    credential(&site, READER, json!({ "cookie": "reddit_session=own" }));
    oauth_app(&site, READER, "own-app-id-2", false, "oauth");
    assert_eq!(tried(&site, "test", 200).await, [app]);

    save(&site, READER, &[("redditAuthPrimary", "cookie")]).await;
    assert_eq!(site.user(READER).reddit_auth_primary.as_deref(), Some("cookie"));
    assert_has(get(&site, "/dashboard").await.html(), r#"<option value="cookie" selected"#);
    assert_eq!(tried(&site, "test", 200).await, [cookie]);
    assert_eq!(BTreeSet::from_iter(credentials(&site)), BTreeSet::from([cookie.to_string()]));
    assert_eq!(tried(&site, "cookieblocked", 200).await, [cookie, app]);
}

#[tokio::test]
async fn a_shared_app_serves_users_without_their_own_authentication_in_the_sharers_order() {
    let site = site(&[]).await;
    let app = "oauth.reddit.com Bearer token-for-shared-app-id-1";
    oauth_app(&site, OWNER, "shared-app-id-1", true, "cookie");
    assert_eq!(tried(&site, "test", 200).await, [app]);
    let dashboard = get(&site, "/dashboard").await;
    assert_has(dashboard.html(), "Requests use an OAuth app another user shares.");
    assert_lacks(dashboard.html(), "shared-app-id-1");

    share_cookie(&site, OWNER, json!({ "cookie": "reddit_session=shared-secret" }));
    let both = ["old.reddit.com reddit_session=shared-secret", app];
    assert_eq!(tried(&site, "cookieblocked", 200).await, both);
    oauth_app(&site, OWNER, "shared-app-id-1", true, "oauth");
    assert_eq!(tried(&site, "cookieblocked", 200).await, [app]);
}

#[tokio::test]
async fn a_way_the_first_sharer_keeps_private_comes_from_the_next_sharer() {
    let site = site(&[]).await;
    share_cookie(&site, OWNER, json!({ "cookie": "reddit_session=first" }));
    oauth_app(&site, OWNER, "private-app-id-1", false, "oauth");
    oauth_app(&site, SECOND_OWNER, "second-app-id-3", true, "cookie");
    let expected = ["old.reddit.com reddit_session=first", "oauth.reddit.com Bearer token-for-second-app-id-3"];
    assert_eq!(tried(&site, "cookieblocked", 200).await, expected);
    assert_lacks(&format!("{:?}", site.web.sent()), "token-for-private-app-id-1");
}

#[tokio::test]
async fn an_app_is_shared_only_while_checked_and_only_when_there_is_one() {
    let site = site(&[]).await;
    save(&site, OWNER, &[("redditOAuthAppId", "shared-app-id-5"), ("shareRedditOAuth", "1")]).await;
    assert_matches(site.get("/dashboard").by(OWNER).await.html(), r#"id="share-reddit-oauth"[^>]*checked"#);
    assert_eq!(get(&site, "/r/test").await.status, 200);
    // Their own authentication keeps a reader off what others share.
    credential(&site, READER, json!({ "cookie": "reddit_session=own" }));
    assert_eq!(tried(&site, "cookieblocked", 502).await, ["old.reddit.com reddit_session=own"]);
    credential(&site, READER, Value::Null);

    save(&site, OWNER, &[]).await;
    assert!(!site.user(OWNER).share_reddit_oauth);
    assert_eq!(get(&site, "/r/test").await.status, 502);
    save(&site, SECOND_OWNER, &[("shareRedditOAuth", "1")]).await;
    assert!(!site.user(SECOND_OWNER).share_reddit_oauth);
}

const INSTANCE: [(&str, &str); 2] = [("USE_REDDIT_OAUTH", "true"), ("REDDIT_APP_ID", "instance-app-1")];
const INSTANCE_APP: &str = "oauth.reddit.com Bearer token-for-instance-app-1";

/// How the dashboard says requests go out.
async fn plan(site: &Site) -> String {
    capture(get(site, "/dashboard").await.html(), r"(Requests use [^.<]*\.)")
}

#[tokio::test]
async fn the_instances_app_serves_users_without_their_own_then_what_others_share() {
    let site = site(&INSTANCE).await;
    site.wait_for_log("Reddit granted the instance's OAuth app a token").await;
    assert_has(&site.log(), "Reddit OAuth app from REDDIT_APP_ID is on for every user");
    assert_eq!(tried(&site, "test", 200).await, [INSTANCE_APP]);
    assert_eq!(plan(&site).await, "Requests use this instance's OAuth app.");

    share_cookie(&site, OWNER, json!({ "cookie": "reddit_session=shared-secret" }));
    let expected = [INSTANCE_APP, "old.reddit.com reddit_session=shared-secret"];
    assert_eq!(tried(&site, "oauthblocked", 200).await, expected);
    assert_eq!(plan(&site).await, "Requests use this instance's OAuth app, then a cookie another user shares.");
}

#[tokio::test]
async fn the_instances_app_backs_up_users_own_authentication_and_is_tried_once() {
    let site = site(&INSTANCE).await;
    let cookie = "old.reddit.com reddit_session=own";
    credential(&site, READER, json!({ "cookie": "reddit_session=own" }));
    assert_eq!(tried(&site, "cookieblocked", 200).await, [cookie, INSTANCE_APP]);
    assert_eq!(plan(&site).await, "Requests use your saved credential, then this instance's OAuth app.");

    oauth_app(&site, READER, "instance-app-1", false, "oauth");
    assert_eq!(tried(&site, "oauthblocked", 200).await, [INSTANCE_APP, cookie]);
    assert_eq!(plan(&site).await, "Requests use your OAuth app, then your saved credential.");
}

#[tokio::test]
async fn with_an_instance_app_readers_need_no_settings_and_visitors_still_sign_in() {
    let site = site(&INSTANCE).await;
    let page = get(&site, "/r/broken").await;
    assert_has(page.text(), "Check Reddit authentication");
    assert_lacks(page.text(), "Add Reddit authentication");
    site.web.forget();
    assert!(site.get("/r/test").await.goes_to().starts_with("/login?"));
    assert!(asked(&site).is_empty());
}

#[tokio::test]
async fn an_instance_app_reddit_refuses_is_reported_and_reddont_serves_without_it() {
    let site = site(&[INSTANCE[0], ("REDDIT_APP_ID", "instance-app-refused")]).await;
    site.wait_for_log("[WARN] Reddit refused an OAuth token request").await;
    assert_lacks(&site.log(), "Reddit granted");
    assert_eq!(site.get("/login").await.status, 200);
}
