//! What reddont asks Reddit for, and what it makes of the answers.
use crate::support::{logged, map, pairs};
use crate::web::{Reply, Sent, Web};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reddont::geddit::{Account, Geddit, Thread, WriteError, Written};
use reddont::params::Params;
use reddont::reddit_auth::{Access, Credential, Way};
use reddont::upstream::Upstream;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};

const TOKEN_PATH: &str = "/api/v1/access_token";

fn client() -> Geddit {
    Geddit::new(Upstream::new(true))
}

fn none() -> Params {
    Params::new()
}

fn signed_out() -> Access {
    Access::default()
}

fn session() -> Credential {
    Credential { authorization: None, cookie: Some("reddit_session=abc".into()) }
}

fn token() -> Credential {
    Credential { authorization: Some("Bearer abc".into()), cookie: None }
}

fn cookie() -> Access {
    Access(vec![Way::Headers(session())])
}

fn bearer() -> Access {
    Access(vec![Way::Headers(token())])
}

fn app(id: &str) -> Access {
    Access(vec![Way::App(id.into())])
}

fn then(first: Access, fallback: Access) -> Access {
    Access([first.0, fallback.0].concat())
}

fn listing(children: &[Value], after: Option<&str>) -> Value {
    json!({ "kind": "Listing", "data": { "after": after, "children": children } })
}

fn post(id: &str) -> Value {
    json!({ "kind": "t3", "data": { "id": id, "title": format!("Post {id}") } })
}

fn thing(name: &str, data: Value) -> Value {
    let mut thing = json!({ "kind": name[..2], "data": { "name": name, "id": name[3..] } });
    thing["data"].as_object_mut().unwrap().extend(data.as_object().unwrap().clone());
    thing
}

fn plain(name: &str) -> Value {
    thing(name, json!({}))
}

fn next_link(after: Option<&str>) -> String {
    after.map_or(String::new(), |after| {
        format!(r#"<a href="https://old.reddit.com/x/?count=25&amp;after={after}" rel="nofollow next">next</a>"#)
    })
}

fn feed_page(posts: &[(&str, &str)], after: Option<&str>) -> Reply {
    let rows = posts.iter().map(|(name, community)| {
        format!(r#"<div class=" thing link" data-fullname="{name}" data-subreddit-fullname="{community}" data-promoted="false"></div>"#)
    });
    let rows: String = rows.collect();
    let next = next_link(after);
    Reply::html(format!(
        r#"<div id="siteTable" class="sitetable linklisting">{rows}<span class="next-button">{next}</span></div>"#
    ))
}

fn search_page(names: &[&str], after: Option<&str>) -> Reply {
    let rows: String =
        names.iter().map(|name| format!(r#"<div class=" search-result" data-fullname="{name}"></div>"#)).collect();
    let next = next_link(after);
    Reply::html(format!(
        r#"<div class=" listing search-result-listing">{rows}<span class="nextprev">{next}</span></div>"#
    ))
}

/// The things asked for by name, in Reddit's own order: reversed, so callers
/// must restore the page's order.
fn info(things: &[Value], sent: &Sent) -> Reply {
    let names = sent.param("id");
    let found = names.split(',').filter_map(|name| things.iter().find(|thing| thing["data"]["name"] == name));
    let mut found: Vec<Value> = found.cloned().collect();
    found.reverse();
    Reply::json(listing(&found, None))
}

/// Serves old Reddit's pages by path, and /api/info.api from `things`.
fn old_reddit<const N: usize>(
    pages: [(&'static str, Reply); N],
    things: Vec<Value>,
) -> impl Fn(&Sent) -> Reply + Send + Sync + 'static {
    move |sent| {
        if sent.url.path() == "/api/info.api" {
            return info(&things, sent);
        }
        let page = pages.iter().find(|(path, _)| *path == sent.url.path());
        page.map_or_else(|| Reply::new(404, "not found"), |(_, page)| page.clone())
    }
}

fn names(things: &[Value]) -> Vec<&str> {
    things.iter().map(|thing| thing["data"]["name"].as_str().unwrap()).collect()
}

fn unexpected(_: &Sent) -> Reply {
    Reply::failed("Unexpected request")
}

fn with_fields(id: &str) -> Thread {
    Thread { submission: post(id), comments: Vec::new() }
}

#[tokio::test]
async fn listings_sanitize_the_sort_and_community_path() {
    let web = Web::start(|_| Reply::json(listing(&[post("a")], Some("t3_a")))).await;
    let reddit = client();
    let week = Params::from([("t", "week")]);
    let found = reddit.submissions("bogus", "r/Test+bad name+other", &week, &signed_out()).await.unwrap();
    assert_eq!((found.after.as_deref(), found.items), (Some("t3_a"), vec![post("a")]));
    reddit.submissions("new", "", &none(), &signed_out()).await;

    let sent = web.sent();
    assert_eq!([sent[0].url.path(), sent[1].url.path()], ["/r/Test+other/hot.json", "/new.json"]);
    assert_eq!(sent[0].params(), map(&[("limit", "20"), ("include_over_18", "true"), ("t", "week")]));
}

#[tokio::test]
async fn bearer_feeds_go_to_oauth_and_signed_out_feeds_to_www() {
    let web = Web::start(|_| Reply::json(listing(&[post("a")], Some("t3_a")))).await;
    let reddit = client();
    let found = reddit.submissions("new", "all", &none(), &bearer()).await.unwrap();
    assert_eq!((found.after.as_deref(), found.items), (Some("t3_a"), vec![post("a")]));
    reddit.submissions("new", "all", &none(), &signed_out()).await;
    assert_eq!(web.addresses(), ["https://oauth.reddit.com/r/all/new", "https://www.reddit.com/r/all/new.json"]);
    assert_eq!(web.sent()[0].header("Authorization"), Some("Bearer abc"));
}

#[tokio::test]
async fn sends_the_readers_stored_credential() {
    let web = Web::start(|_| Reply::json(listing(&[], None))).await;
    client().subreddit("test", &cookie()).await;
    client().subreddit("test", &signed_out()).await;
    assert_eq!(web.urls(), ["https://old.reddit.com/r/test/about.json", "https://www.reddit.com/r/test/about.json"]);
    assert_eq!(web.sent()[0].header("Cookie"), Some("reddit_session=abc"));
}

#[tokio::test]
async fn makes_no_about_request_for_a_multireddit_which_has_no_about_page() {
    let web = Web::start(|_| Reply::json(listing(&[], None))).await;
    assert_eq!(client().subreddit("test+other", &cookie()).await, None);
    assert!(web.sent().is_empty());
}

fn basic(app: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("{app}:")))
}

/// Grants a numbered token per request to one app, and refuses others.
fn oauth_reddit(
    app: &'static str,
    answer: impl Fn(&Sent) -> Reply + Send + Sync + 'static,
) -> impl Fn(&Sent) -> Reply + Send + Sync + 'static {
    let granted = AtomicU32::new(0);
    move |sent| {
        if sent.url.path() != TOKEN_PATH {
            return answer(sent);
        }
        if sent.header("Authorization") != Some(&basic(app)) {
            return Reply::json(json!({ "message": "Unauthorized", "error": 401 })).status(401);
        }
        let token = format!("token-{}", granted.fetch_add(1, Ordering::Relaxed) + 1);
        Reply::json(json!({ "access_token": token, "token_type": "bearer", "expires_in": 86400, "scope": "*" }))
    }
}

#[tokio::test]
async fn gets_an_installed_apps_token_once_then_reads_oauth_with_it() {
    let web = Web::start(oauth_reddit("installed-app-1", |_| Reply::json(listing(&[post("a")], None)))).await;
    let reddit = client();
    let app = app("installed-app-1");
    let found = reddit.submissions("new", "test", &Params::from([("t", "day")]), &app).await.unwrap();
    assert_eq!((found.after, found.items), (None, vec![post("a")]));
    reddit.search_submissions("gpu", &none(), &app).await;

    let addresses = [
        "https://www.reddit.com/api/v1/access_token",
        "https://oauth.reddit.com/r/test/new",
        "https://oauth.reddit.com/search",
    ];
    assert_eq!(web.addresses(), addresses);
    let sent = web.sent();
    assert_eq!(sent[0].method, "POST");
    assert_eq!(sent[0].header("Authorization"), Some(basic("installed-app-1").as_str()));
    let grant =
        [("grant_type", "https://oauth.reddit.com/grants/installed_client"), ("device_id", "DO_NOT_TRACK_THIS_DEVICE")];
    assert_eq!(pairs(&sent[0].body), map(&grant));
    assert_eq!(sent[1].params(), map(&[("limit", "20"), ("include_over_18", "true"), ("t", "day")]));
    assert_eq!(sent[1].header("Authorization"), Some("Bearer token-1"));
    assert_eq!(sent[1].header("Cookie"), None);
}

#[tokio::test]
async fn shares_one_token_request_and_renews_the_token_before_it_expires() {
    let granted = AtomicU32::new(0);
    let web = Web::start(move |sent| {
        if sent.url.path() != TOKEN_PATH {
            return Reply::json(listing(&[], None));
        }
        let token = format!("token-{}", granted.fetch_add(1, Ordering::Relaxed) + 1);
        Reply::json(json!({ "access_token": token, "expires_in": 600 }))
    })
    .await;
    let reddit = client();
    let (app, options) = (app("renewed-app-1"), none());
    tokio::join!(reddit.submissions("hot", "a", &options, &app), reddit.submissions("hot", "b", &options, &app));
    // Renewed 5 minutes early.
    reddont::test_hooks::move_clock(5.0 * 60.0 * 1000.0 + 1.0);
    reddit.submissions("hot", "c", &options, &app).await;

    let mut sent: Vec<String> = web
        .sent()
        .iter()
        .map(|sent| match sent.url.path() {
            TOKEN_PATH => "token".into(),
            path => format!("{path} {}", sent.header("Authorization").unwrap()),
        })
        .collect();
    // The two feeds load at the same time, so either can come first.
    sent[1..3].sort();
    let expected = ["token", "/r/a/hot Bearer token-1", "/r/b/hot Bearer token-1", "token", "/r/c/hot Bearer token-2"];
    assert_eq!(sent, expected);
}

#[tokio::test]
async fn asks_for_a_new_token_when_oauth_stops_accepting_one() {
    let web = Web::start(oauth_reddit("revoked-token-app", |sent| match sent.header("Authorization") {
        Some("Bearer token-1") => Reply::json(json!({ "message": "Unauthorized", "error": 401 })).status(401),
        _ => Reply::json(listing(&[post("a")], None)),
    }))
    .await;
    logged("warn");
    let reddit = client();
    let app = app("revoked-token-app");
    assert!(reddit.submissions("hot", "test", &none(), &app).await.is_none());
    assert_eq!(reddit.submissions("hot", "test", &none(), &app).await.unwrap().items, [post("a")]);
    let sent = web.sent();
    let used: Vec<_> = sent.iter().map(|sent| sent.header("Authorization").unwrap()).collect();
    let basic = basic("revoked-token-app");
    assert_eq!(used, [basic.as_str(), "Bearer token-1", basic.as_str(), "Bearer token-2"]);
}

#[tokio::test]
async fn skips_an_app_reddit_refuses_without_asking_again_for_a_minute() {
    let thread = json!([listing(&[post("post1")], None), listing(&[], None)]);
    let web = Web::start(oauth_reddit("another-app", move |_| Reply::json(thread.clone()))).await;
    logged("warn");
    let reddit = client();
    for _ in 0..2 {
        let found = reddit.submission_comments("post1", &none(), &then(app("refused-app-1"), cookie())).await;
        assert_eq!(found, Some(with_fields("post1")));
    }
    assert_eq!(reddit.submission_comments("post1", &none(), &app("refused-app-1")).await, None);
    let thread = "https://old.reddit.com/comments/post1.json";
    assert_eq!(web.addresses(), ["https://www.reddit.com/api/v1/access_token", thread, thread]);
    assert!(logged("warn").contains(&json!(["Reddit refused an OAuth token request", { "status": 401 }])));
}

#[tokio::test]
async fn logs_the_reason_reddit_gives_for_refusing_an_app_but_not_the_app() {
    let _web = Web::start(|_| Reply::json(json!({ "error": "unsupported_grant_type" })).status(400)).await;
    logged("warn");
    assert_eq!(client().submission_comments("post1", &none(), &app("refused-app-2")).await, None);
    let line = json!(["Reddit refused an OAuth token request", { "status": 400, "error": "unsupported_grant_type" }]);
    assert_eq!(logged("warn"), [line]);
}

#[tokio::test]
async fn treats_a_token_request_that_cant_reach_reddit_like_a_refusal() {
    let web = Web::start(|_| Reply::failed("fetch failed")).await;
    logged("warn");
    assert!(client().submissions("hot", "test", &none(), &app("unreachable-app-1")).await.is_none());
    assert_eq!(web.targets(), [TOKEN_PATH]);
    assert_eq!(logged("warn"), [json!(["Reddit OAuth token request failed", { "error": "fetch failed" }])]);
}

#[tokio::test]
async fn retries_with_the_fallback_when_reddit_refuses_the_first_way() {
    let web = Web::start(|sent| {
        if sent.url.path() == TOKEN_PATH {
            return Reply::json(json!({ "access_token": "fallback-token", "expires_in": 86400 }));
        }
        if sent.host() == "old.reddit.com" {
            return Reply::blocked();
        }
        Reply::json(json!([listing(&[post("post1")], None), listing(&[], None)]))
    })
    .await;
    logged("warn");
    let found = client().submission_comments("post1", &none(), &then(cookie(), app("fallback-app-1"))).await;
    assert_eq!(found, Some(with_fields("post1")));
    let addresses = [
        "https://old.reddit.com/comments/post1.json",
        "https://www.reddit.com/api/v1/access_token",
        "https://oauth.reddit.com/comments/post1",
    ];
    assert_eq!(web.addresses(), addresses);
    assert_eq!(web.sent()[2].header("Cookie"), None);
}

#[tokio::test]
async fn makes_one_request_when_the_first_way_works() {
    let web = Web::start(|_| Reply::json(listing(&[post("a")], None))).await;
    assert!(client().submissions("hot", "test", &none(), &then(bearer(), cookie())).await.is_some());
    assert_eq!(web.addresses(), ["https://oauth.reddit.com/r/test/hot"]);
}

#[tokio::test]
async fn searches_communities_with_the_fallback_when_the_first_answer_is_empty() {
    let web = Web::start(|sent| {
        let found = if sent.host() == "oauth.reddit.com" { vec![plain("t5_a")] } else { vec![] };
        Reply::json(listing(&found, None))
    })
    .await;
    logged("warn");
    let reddit = client();
    for access in [then(cookie(), bearer()), then(bearer(), cookie())] {
        let found = reddit.search_subreddits("gpu", &none(), &access).await.unwrap();
        assert_eq!((found.after, found.items), (None, vec![plain("t5_a")]));
    }
    // An empty answer beats a failed fallback.
    web.answer(|sent| match sent.host() {
        "oauth.reddit.com" => Reply::blocked(),
        _ => Reply::json(listing(&[], None)),
    });
    let found = reddit.search_subreddits("gpu", &none(), &then(cookie(), bearer())).await.unwrap();
    assert!(found.after.is_none() && found.items.is_empty());
}

#[tokio::test]
async fn finds_nothing_when_every_way_fails() {
    let web = Web::start(|_| Reply::blocked()).await;
    logged("warn");
    assert_eq!(client().submission_comments("post1", &none(), &then(cookie(), bearer())).await, None);
    let sent = web.sent();
    assert_eq!(sent.iter().map(Sent::host).collect::<Vec<_>>(), ["old.reddit.com", "oauth.reddit.com"]);
}

fn one_comment() -> Value {
    json!({ "kind": "t1", "data": { "id": "c1" } })
}

#[tokio::test]
async fn requests_the_post_and_a_single_thread_with_the_chosen_options() {
    let web =
        Web::start(|_| Reply::json(json!([listing(&[post("post1")], None), listing(&[one_comment()], None)]))).await;
    let reddit = client();
    let (new, top) = (Params::from([("sort", "new")]), Params::from([("sort", "top")]));
    let expected = Some(Thread { submission: post("post1"), comments: vec![one_comment()] });
    assert_eq!(reddit.submission_comments("post1", &new, &signed_out()).await, expected);
    reddit.comment_thread("post1", "c1", &top, &signed_out()).await;
    assert_eq!(web.targets(), ["/comments/post1.json?sort=new", "/comments/post1/comment/c1.json?sort=top"]);

    // A cookie's go to old.reddit.com, a token's to oauth.reddit.com.
    let web =
        Web::start(|_| Reply::json(json!([listing(&[post("post1")], None), listing(&[one_comment()], None)]))).await;
    assert_eq!(reddit.submission_comments("post1", &new, &cookie()).await, expected);
    reddit.comment_thread("post1", "c1", &top, &cookie()).await;
    reddit.submission_comments("post1", &new, &bearer()).await;
    let urls = [
        "https://old.reddit.com/comments/post1.json?sort=new",
        "https://old.reddit.com/comments/post1/comment/c1.json?sort=top",
        "https://oauth.reddit.com/comments/post1?sort=new",
    ];
    assert_eq!(web.urls(), urls);
    assert_eq!(web.sent()[0].header("Cookie"), Some("reddit_session=abc"));
}

#[tokio::test]
async fn finds_nothing_in_a_thread_without_its_post() {
    let _web = Web::start(|_| Reply::json(json!([listing(&[], None), listing(&[], None)]))).await;
    logged("warn");
    assert_eq!(client().submission_comments("post1", &none(), &signed_out()).await, None);
}

fn more(things: Value) -> Reply {
    Reply::json(json!({ "json": { "errors": [], "data": { "things": things } } }))
}

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

#[tokio::test]
async fn loads_more_comments_in_a_batch_with_all_ids_the_sort_and_the_stored_credential() {
    let web = Web::start(|_| more(json!([one_comment()]))).await;
    let reddit = client();
    let found = reddit.more_comments("post1", &ids(&["c1", "c2"]), "new", &cookie()).await;
    assert_eq!(found, Some(vec![one_comment()]));
    reddit.more_comments("post1", &ids(&["c1"]), "top", &bearer()).await;
    let addresses = ["https://old.reddit.com/api/morechildren.api", "https://oauth.reddit.com/api/morechildren"];
    assert_eq!(web.addresses(), addresses);
    let sent = web.sent();
    let params = map(&[("api_type", "json"), ("link_id", "t3_post1"), ("children", "c1,c2"), ("sort", "new")]);
    assert_eq!(sent[0].params(), params);
    assert_eq!(sent[0].header("Cookie"), Some("reddit_session=abc"));
    assert_eq!(sent[1].header("Authorization"), Some("Bearer abc"));
}

#[tokio::test]
async fn rejects_invalid_ids_and_oversized_batches_of_more_comments_before_asking() {
    let web = Web::start(unexpected).await;
    let reddit = client();
    for (post, children) in
        [("../post", ids(&["a"])), ("post1", ids(&["a&b"])), ("post1", vec!["a".into(); 101]), ("", ids(&["a"]))]
    {
        assert_eq!(reddit.more_comments(post, &children, "", &signed_out()).await, None, "{post}");
    }
    assert!(web.sent().is_empty());
}

#[tokio::test]
async fn tells_no_more_comments_from_http_api_and_malformed_response_failures() {
    let web = Web::start(|_| more(json!([]))).await;
    logged("warn");
    let children = ids(&["a"]);
    assert_eq!(client().more_comments("post1", &children, "", &signed_out()).await, Some(vec![]));
    for reply in [
        Reply::new(503, "unavailable"),
        Reply::json(json!({ "json": { "errors": [["RATELIMIT"]], "data": { "things": [] } } })),
        Reply::json(json!({ "json": { "data": {} } })),
        Reply::json(json!({ "json": { "data": { "things": [null] } } })),
        Reply::new(200, "<html>not JSON</html>"),
    ] {
        let what = format!("{reply:?}");
        web.answer(move |_| reply.clone());
        assert_eq!(client().more_comments("post1", &children, "", &signed_out()).await, None, "{what}");
    }
}

#[tokio::test]
async fn rejects_unsafe_identifiers_before_making_a_request() {
    let web = Web::start(|_| Reply::json(listing(&[], None))).await;
    let reddit = client();
    let (options, access) = (none(), signed_out());
    assert_eq!(reddit.subreddit("../user/someone", &access).await, None);
    assert_eq!(reddit.submission_comments("../api/me", &options, &access).await, None);
    assert_eq!(reddit.comment_thread("post1", "c1/../../me", &options, &access).await, None);
    assert_eq!(reddit.comment_thread("", "c1", &options, &access).await, None);
    assert!(reddit.search_all("gpu", "//evil.example/x", &options, &access).await.is_none());
    assert!(web.sent().is_empty());
}

#[tokio::test]
async fn searches_posts_communities_and_a_single_community() {
    let web = Web::start(|_| Reply::json(listing(&[post("a")], Some("t3_a")))).await;
    let reddit = client();
    let access = signed_out();
    let found = reddit.search_submissions("gpu", &Params::from([("sort", "new")]), &access).await.unwrap();
    assert_eq!((found.after.as_deref(), found.items), (Some("t3_a"), vec![post("a")]));
    reddit.search_subreddits("gpu", &none(), &access).await;
    let restricted = Params::from([("restrict_sr", "on"), ("type", "link")]);
    reddit.search_all("gpu", "buildapcsales", &restricted, &access).await;

    let sent = web.sent();
    let paths: Vec<_> = sent.iter().map(|sent| sent.url.path()).collect();
    assert_eq!(paths, ["/search.json", "/subreddits/search.json", "/r/buildapcsales/search.json"]);
    assert_eq!(sent[0].params(), map(&[("sort", "new"), ("q", "gpu"), ("type", "link")]));
    assert_eq!(sent[1].params(), map(&[("limit", "25"), ("include_over_18", "false"), ("q", "gpu")]));
    assert_eq!(["q", "restrict_sr", "type"].map(|name| sent[2].param(name)), ["gpu", "on", "link"]);
}

#[tokio::test]
async fn searches_communities_from_old_reddits_json_when_sending_a_cookie() {
    let web = Web::start(|_| Reply::json(listing(&[post("a")], Some("t3_a")))).await;
    let reddit = client();
    let found = reddit.search_subreddits("gpu", &none(), &cookie()).await.unwrap();
    assert_eq!((found.after.as_deref(), found.items), (Some("t3_a"), vec![post("a")]));
    reddit.search_submissions("gpu", &none(), &bearer()).await;
    reddit.search_submissions("gpu", &none(), &signed_out()).await;
    let addresses = [
        "https://old.reddit.com/subreddits/search.json",
        "https://oauth.reddit.com/search",
        "https://www.reddit.com/search.json",
    ];
    assert_eq!(web.addresses(), addresses);
    assert_eq!(web.sent()[0].header("Cookie"), Some("reddit_session=abc"));
}

#[tokio::test]
async fn merges_the_community_and_post_listings_of_a_mixed_search() {
    let community = json!({ "kind": "t5", "data": { "display_name": "gpus" } });
    let answer = json!([listing(std::slice::from_ref(&community), None), listing(&[post("a")], Some("t3_a"))]);
    let web = Web::start(move |_| Reply::json(answer.clone())).await;
    let found = client().search_all("gpu", "", &none(), &signed_out()).await.unwrap();
    assert_eq!((found.after.as_deref(), found.items), (Some("t3_a"), vec![community, post("a")]));
    assert_eq!(web.sent()[0].param("type"), "sr,link,user");
}

fn in_community(name: &str, community: &str) -> Value {
    thing(name, json!({ "subreddit_id": community }))
}

fn detailed(name: &str, community: &str) -> Value {
    thing(name, json!({ "subreddit_id": community, "sr_detail": plain(community)["data"] }))
}

#[tokio::test]
async fn reads_a_feeds_page_then_loads_its_posts_and_their_communities() {
    let things = vec![in_community("t3_a", "t5_x"), in_community("t3_b", "t5_y"), plain("t5_x"), plain("t5_y")];
    let page = feed_page(&[("t3_a", "t5_x"), ("t3_b", "t5_y")], Some("t3_b"));
    let web = Web::start(old_reddit([("/r/all/new/", page)], things)).await;
    let options = Params::from([("sr_detail", "true"), ("after", "t3_z"), ("count", "25")]);
    let found = client().submissions("new", "all", &options, &cookie()).await.unwrap();
    assert_eq!(found.after.as_deref(), Some("t3_b"));
    assert_eq!(found.items, [detailed("t3_a", "t5_x"), detailed("t3_b", "t5_y")]);
    let urls = [
        "https://old.reddit.com/r/all/new/?limit=20&include_over_18=true&after=t3_z&count=25",
        "https://old.reddit.com/api/info.api?id=t3_a%2Ct3_b%2Ct5_x%2Ct5_y",
    ];
    assert_eq!(web.urls(), urls);
    let sent = web.sent();
    assert!(sent.iter().all(|sent| sent.header("Cookie") == Some("reddit_session=abc")));
    assert_eq!([sent[0].header("Accept"), sent[1].header("Accept")], [Some("text/html"), Some("application/json")]);
    assert!(!sent[0].follows_redirects);
}

#[tokio::test]
async fn keeps_the_pages_order_and_skips_posts_reddit_no_longer_returns() {
    let page = feed_page(&[("t3_a", ""), ("t3_gone", ""), ("t3_c", "")], None);
    let web = Web::start(old_reddit([("/hot/", page)], vec![plain("t3_a"), plain("t3_c")])).await;
    let found = client().submissions("hot", "", &none(), &cookie()).await.unwrap();
    assert_eq!((found.after, found.items), (None, vec![plain("t3_a"), plain("t3_c")]));
    assert_eq!(web.sent()[1].param("id"), "t3_a,t3_gone,t3_c");
}

#[tokio::test]
async fn loads_posts_in_batches_of_100() {
    let all: Vec<String> = (0..101).map(|number| format!("t3_p{number}")).collect();
    let rows: Vec<(&str, &str)> = all.iter().map(|name| (name.as_str(), "")).collect();
    let things = all.iter().map(|name| plain(name)).collect();
    let web = Web::start(old_reddit([("/r/test/hot/", feed_page(&rows, None))], things)).await;
    let options = Params::from([("limit", "101")]);
    let found = client().submissions("hot", "test", &options, &cookie()).await.unwrap();
    assert_eq!(names(&found.items), all);
    // Both are sent at once, so either can arrive first.
    let mut sizes: Vec<usize> = web.sent()[1..].iter().map(|sent| sent.param("id").split(',').count()).collect();
    sizes.sort();
    assert_eq!(sizes, [1, 100]);
}

#[tokio::test]
async fn makes_no_info_request_for_an_empty_page() {
    let page = Reply::html(r#"<div id="siteTable"><p id="noresults" class="error">nothing here</p></div>"#);
    let web = Web::start(old_reddit([("/r/quiet/hot/", page)], vec![])).await;
    let found = client().submissions("hot", "quiet", &none(), &cookie()).await.unwrap();
    assert!(found.after.is_none() && found.items.is_empty());
    assert_eq!(web.sent().len(), 1);
}

#[tokio::test]
async fn finds_nothing_when_reddit_refuses_redirects_or_sends_no_listing() {
    let web = Web::start(unexpected).await;
    logged("warn");
    for (page, message, details) in [
        (Reply::blocked(), "Reddit refused a feed request", json!({ "host": "old.reddit.com", "status": 403 })),
        (
            Reply::redirect(302, "https://old.reddit.com/subreddits/search?q=test"),
            "Reddit refused a feed request",
            json!({ "host": "old.reddit.com", "status": 302, "location": "https://old.reddit.com/subreddits/search" }),
        ),
        (
            Reply::html(r#"<form id="login-form"></form>"#),
            "Reddit sent a feed page without a listing",
            json!({ "host": "old.reddit.com", "status": 200 }),
        ),
    ] {
        web.answer(old_reddit([("/r/test/hot/", page)], vec![]));
        assert!(client().submissions("hot", "test", &none(), &cookie()).await.is_none());
        assert_eq!(web.sent().len(), 1);
        assert_eq!(logged("warn"), [json!([message, details])]);
    }

    web.answer(|sent| match sent.url.path() {
        "/api/info.api" => Reply::blocked(),
        _ => feed_page(&[("t3_a", "")], None),
    });
    assert!(client().submissions("hot", "test", &none(), &cookie()).await.is_none());
    let line = json!(["Reddit refused a feed request", { "host": "old.reddit.com", "status": 403 }]);
    assert_eq!(logged("warn"), [line]);
}

#[tokio::test]
async fn follows_a_multis_redirect_to_its_canonical_spelling_and_goes_there_directly_next_time() {
    let redirect = Reply::redirect(301, "/r/linux+programming/hot/?limit=20&include_over_18=true");
    let pages = [
        ("/r/Linux+Programming+gone/hot/", redirect),
        ("/r/linux+programming/hot/", feed_page(&[("t3_a", "")], Some("t3_a"))),
    ];
    let web = Web::start(old_reddit(pages, vec![plain("t3_a")])).await;
    let reddit = client();
    for options in [none(), Params::from([("after", "t3_a"), ("count", "25")])] {
        let found = reddit.submissions("hot", "Linux+Programming+gone", &options, &cookie()).await.unwrap();
        assert_eq!((found.after.as_deref(), found.items), (Some("t3_a"), vec![plain("t3_a")]));
    }
    let targets = [
        "/r/Linux+Programming+gone/hot/?limit=20&include_over_18=true",
        "/r/linux+programming/hot/?limit=20&include_over_18=true",
        "/api/info.api?id=t3_a",
        "/r/linux+programming/hot/?limit=20&include_over_18=true&after=t3_a&count=25",
        "/api/info.api?id=t3_a",
    ];
    assert_eq!(web.targets(), targets);
    assert!(web.sent().iter().all(|sent| sent.header("Cookie") == Some("reddit_session=abc")));
}

#[tokio::test]
async fn refuses_redirects_to_another_kind_of_page_another_host_or_in_a_loop() {
    let pages = [
        ("/r/gone/hot/", Reply::redirect(302, "https://old.reddit.com/subreddits/search?q=gone")),
        (
            "/r/signedout/hot/",
            Reply::redirect(302, "/login/?dest=https%3A%2F%2Fold.reddit.com%2Fr%2Fsignedout%2Fhot%2F"),
        ),
        ("/r/elsewhere/hot/", Reply::redirect(302, "https://www.reddit.com/r/elsewhere/hot/")),
        ("/r/loop/hot/", Reply::redirect(302, "/r/Loop/hot/")),
        ("/r/Loop/hot/", Reply::redirect(302, "/r/loop/hot/")),
    ];
    let web = Web::start(old_reddit(pages, vec![])).await;
    logged("warn");
    let reddit = client();
    for community in ["gone", "signedout", "elsewhere", "loop"] {
        assert!(reddit.submissions("hot", community, &none(), &cookie()).await.is_none(), "{community}");
    }
    let warned = logged("warn");
    let locations: Vec<_> = warned.iter().map(|args| &args[1]["location"]).collect();
    let expected = [
        "https://old.reddit.com/subreddits/search",
        "https://old.reddit.com/login/",
        "https://www.reddit.com/r/elsewhere/hot/",
        "https://old.reddit.com/r/Loop/hot/",
    ];
    assert_eq!(locations, expected);
    let sent = web.sent();
    let paths: Vec<_> = sent.iter().map(|sent| sent.url.path()).collect();
    let asked =
        ["/r/gone/hot/", "/r/signedout/hot/", "/r/elsewhere/hot/", "/r/loop/hot/", "/r/Loop/hot/", "/r/loop/hot/"];
    assert_eq!(paths, asked);
    assert!(reddit.canonical_pages().is_empty());
}

#[tokio::test]
async fn keeps_the_canonical_paths_of_the_100_most_recently_redirected_pages() {
    let _web = Web::start(|sent| match sent.url.path() {
        path if path.starts_with("/r/A") => Reply::redirect(301, &path.to_lowercase()),
        _ => feed_page(&[], None),
    })
    .await;
    let reddit = client();
    for number in 0..=100 {
        reddit.submissions("hot", &format!("A{number}"), &none(), &cookie()).await;
    }
    let pages = reddit.canonical_pages();
    assert_eq!(pages.len(), 100);
    assert!(pages.iter().all(|(page, _)| page != "/r/A0/hot/"));
    assert!(pages.contains(&("/r/A100/hot/".into(), "/r/a100/hot/".into())));
}

#[tokio::test]
async fn searches_posts_from_the_page_then_loads_their_communities() {
    let things = vec![in_community("t3_a", "t5_x"), in_community("t3_b", "t5_x"), plain("t5_x")];
    let web = Web::start(old_reddit([("/search", search_page(&["t3_a", "t3_b"], Some("t3_b")))], things)).await;
    let options = Params::from([("sr_detail", "true"), ("sort", "new")]);
    let found = client().search_submissions("gpu", &options, &cookie()).await.unwrap();
    assert_eq!(found.after.as_deref(), Some("t3_b"));
    assert_eq!(found.items, [detailed("t3_a", "t5_x"), detailed("t3_b", "t5_x")]);
    let urls = [
        "https://old.reddit.com/search?sort=new&q=gpu&type=link",
        "https://old.reddit.com/api/info.api?id=t3_a%2Ct3_b",
        "https://old.reddit.com/api/info.api?id=t5_x",
    ];
    assert_eq!(web.urls(), urls);
}

#[tokio::test]
async fn keeps_search_results_when_their_communities_fail_to_load() {
    let _web = Web::start(|sent| match (sent.url.path(), sent.param("id").as_str()) {
        ("/search", _) => search_page(&["t3_a"], None),
        (_, "t3_a") => Reply::json(listing(&[in_community("t3_a", "t5_x")], None)),
        _ => Reply::blocked(),
    })
    .await;
    logged("warn");
    let options = Params::from([("sr_detail", "true")]);
    let found = client().search_submissions("gpu", &options, &cookie()).await.unwrap();
    assert_eq!((found.after, found.items), (None, vec![in_community("t3_a", "t5_x")]));
}

#[tokio::test]
async fn searches_a_community_or_communities_and_posts_from_the_page() {
    let pages = [
        ("/r/buildapcsales/search", search_page(&["t5_x", "t3_a"], None)),
        ("/search", search_page(&["t5_x", "t3_a"], Some("t3_a"))),
    ];
    let web = Web::start(old_reddit(pages, vec![plain("t5_x"), plain("t3_a")])).await;
    let reddit = client();
    let restricted = Params::from([("restrict_sr", "on"), ("type", "link")]);
    let within = reddit.search_all("gpu", "buildapcsales", &restricted, &cookie()).await.unwrap();
    assert_eq!((within.after, within.items), (None, vec![plain("t3_a")]));
    let all = reddit.search_all("gpu", "", &none(), &cookie()).await.unwrap();
    assert_eq!((all.after.as_deref(), all.items), (Some("t3_a"), vec![plain("t5_x"), plain("t3_a")]));
    let mut urls = web.urls();
    urls.retain(|url| !url.contains("/api/info.api"));
    let expected = [
        "https://old.reddit.com/r/buildapcsales/search?limit=25&include_over_18=true&type=link&restrict_sr=on&q=gpu",
        "https://old.reddit.com/search?limit=25&include_over_18=true&type=sr%2Clink%2Cuser&q=gpu",
    ];
    assert_eq!(urls, expected);
}

/// Two posts in one community, and a comment on each.
fn saved_things() -> Vec<Value> {
    vec![
        thing("t3_a", json!({ "subreddit_id": "t5_c1", "title": "A" })),
        thing("t3_b", json!({ "subreddit_id": "t5_c1", "title": "B" })),
        thing("t1_x", json!({ "link_id": "t3_b" })),
        thing("t1_y", json!({ "link_id": "t3_a" })),
        thing("t5_c1", json!({ "display_name": "test" })),
    ]
}

#[tokio::test]
async fn loads_saved_posts_and_comments_in_the_order_asked() {
    let things = saved_things();
    let web = Web::start(unexpected).await;
    for (access, endpoint) in [
        (cookie(), "https://old.reddit.com/api/info.api"),
        (bearer(), "https://oauth.reddit.com/api/info"),
        (signed_out(), "https://www.reddit.com/api/info.json"),
    ] {
        web.answer(|sent| info(&saved_things(), sent));
        let asked = ids(&["t1_x", "t3_a", "t3_gone", "t1_x", "t5_c1", "a", "t3_bad id"]);
        let saved = client().saved_things(&asked, &access).await.unwrap();
        assert_eq!(names(&saved), ["t1_x", "t3_a"]);
        assert_eq!(saved[1]["data"]["sr_detail"], things[4]["data"]);
        assert_eq!(saved[0]["data"]["link"], things[1]["data"]);
        // The comment's post and the post's community come in one request.
        assert_eq!(web.addresses(), [endpoint, endpoint]);
        let sent = web.sent();
        assert_eq!([sent[0].param("id"), sent[1].param("id")], ["t1_x,t3_a,t3_gone", "t3_b,t5_c1"]);
    }
}

#[tokio::test]
async fn asks_only_for_the_posts_and_communities_not_already_loaded() {
    let web = Web::start(|sent| info(&saved_things(), sent)).await;
    let saved = client().saved_things(&ids(&["t1_y", "t3_a", "t5_c1"]), &signed_out()).await.unwrap();
    assert_eq!(names(&saved), ["t1_y", "t3_a"]);
    // The comment's post is saved too, so it's the same post.
    let mut link = saved[1]["data"].clone();
    link.as_object_mut().unwrap().remove("sr_detail");
    assert_eq!(saved[0]["data"]["link"], link);
    let sent = web.sent();
    assert_eq!(sent.iter().map(|sent| sent.param("id")).collect::<Vec<_>>(), ["t1_y,t3_a", "t5_c1"]);
}

#[tokio::test]
async fn keeps_saved_things_when_their_posts_and_communities_fail_to_load() {
    let _web = Web::start(|sent| match sent.param("id").contains("t5_c1") {
        true => Reply::blocked(),
        false => info(&saved_things(), sent),
    })
    .await;
    logged("warn");
    let saved = client().saved_things(&ids(&["t1_x", "t3_a"]), &signed_out()).await.unwrap();
    assert_eq!(names(&saved), ["t1_x", "t3_a"]);
    assert!(saved[0]["data"].get("link").is_none() && saved[1]["data"].get("sr_detail").is_none());
}

#[tokio::test]
async fn makes_no_request_without_anything_that_can_be_saved() {
    let web = Web::start(unexpected).await;
    let saved = client().saved_things(&ids(&["t5_c1", "a", "", "t3_../x"]), &signed_out()).await;
    assert_eq!(saved, Some(vec![]));
    assert!(web.sent().is_empty());
}

#[tokio::test]
async fn names_the_writing_account_with_its_post_and_comment_karma() {
    let me = json!({ "name": "reader", "link_karma": 30, "comment_karma": 2688, "modhash": "m" });
    let web = Web::start(unexpected).await;
    for (credential, endpoint, answer) in [
        (session(), "https://old.reddit.com/api/me.json", json!({ "data": me })),
        (token(), "https://oauth.reddit.com/api/v1/me", me.clone()),
    ] {
        web.answer(move |_| Reply::json(answer.clone()));
        let expected = Account { name: "reader".into(), post_karma: Some(30), comment_karma: Some(2688) };
        assert_eq!(client().account(&credential).await, Some(expected));
        assert_eq!(web.addresses(), [endpoint]);
        assert!(!web.sent()[0].follows_redirects);
    }
}

#[tokio::test]
async fn leaves_out_karma_that_isnt_a_whole_number_and_accepts_negative_karma() {
    let _web = Web::start(|_| Reply::json(json!({ "name": "reader", "link_karma": "30", "comment_karma": -4 }))).await;
    let expected = Account { name: "reader".into(), post_karma: None, comment_karma: Some(-4) };
    assert_eq!(client().account(&token()).await, Some(expected));
}

#[tokio::test]
async fn names_no_account_without_a_valid_name_after_a_refusal_or_without_a_credential() {
    let web = Web::start(unexpected).await;
    logged("warn");
    for body in [json!({}), json!({ "name": "../admin" }), json!({ "name": 7 })] {
        web.answer(move |_| Reply::json(body.clone()));
        assert_eq!(client().account(&token()).await, None);
    }
    web.answer(|_| Reply::blocked());
    assert_eq!(client().account(&token()).await, None);
    web.answer(unexpected);
    let blank = Credential { authorization: None, cookie: Some("\n".into()) };
    assert_eq!(client().account(&blank).await, None);
    assert!(web.sent().is_empty());
    // The connection to Reddit fails.
    assert_eq!(client().account(&token()).await, None);
    assert_eq!(web.sent().len(), 1);
}

#[tokio::test]
async fn reads_a_page_of_the_accounts_comments_each_with_its_post() {
    let on_post = thing("t3_p1", json!({ "title": "The post" }));
    let link = json!({ "link_id": "t3_p1" });
    let comments = [thing("t1_x", link.clone()), thing("t1_y", link), plain("t3_stray")];
    let post = on_post.clone();
    let web = Web::start(move |sent| match sent.url.path() {
        "/api/info" => Reply::json(listing(std::slice::from_ref(&post), None)),
        _ => Reply::json(listing(&comments, Some("t1_y"))),
    })
    .await;
    let page = client().account_page("reader", "t1", &token(), Some("t1_w"), 25, 25).await.unwrap();
    assert_eq!(names(&page.items), ["t1_x", "t1_y"]);
    assert!(page.items.iter().all(|item| item["data"]["link"] == on_post["data"]));
    assert_eq!(page.after.as_deref(), Some("t1_y"));
    let urls = [
        "https://oauth.reddit.com/user/reader/comments?limit=25&after=t1_w&count=25",
        "https://oauth.reddit.com/api/info?id=t3_p1",
    ];
    assert_eq!(web.urls(), urls);
    assert!(web.sent().iter().all(|sent| sent.header("Authorization") == Some("Bearer abc")));
}

#[tokio::test]
async fn reads_the_accounts_posts_with_their_communities_asking_only_for_those_left_out() {
    let community = thing("t5_c1", json!({ "display_name": "test" }));
    let posts = [
        thing("t3_a", json!({ "subreddit_id": "t5_c1", "sr_detail": community["data"] })),
        in_community("t3_b", "t5_c1"),
    ];
    let answer = community.clone();
    let web = Web::start(move |sent| match sent.url.path() {
        "/api/info" => Reply::json(listing(std::slice::from_ref(&answer), None)),
        _ => Reply::json(listing(&posts, Some("javascript:x"))),
    })
    .await;
    let page = client().account_page("reader", "t3", &token(), Some("t3_../x"), 0, 25).await.unwrap();
    assert_eq!(page.items.len(), 2);
    assert!(page.items.iter().all(|item| item["data"]["sr_detail"] == community["data"]));
    // A cursor that isn't a fullname ends the listing.
    assert_eq!(page.after, None);
    assert_eq!(web.targets(), ["/user/reader/submitted?limit=25&sr_detail=true", "/api/info?id=t5_c1"]);
}

#[tokio::test]
async fn reads_a_cookies_page_from_old_reddit_then_the_things_and_their_posts() {
    let on_post = thing("t3_p1", json!({ "title": "The post" }));
    let comment = thing("t1_x", json!({ "link_id": "t3_p1" }));
    let rows = r#"<div class="thing" data-fullname="t1_x"></div>"#;
    let page = Reply::html(format!(r#"<div id="siteTable">{rows}{}</div>"#, next_link(Some("t1_x"))));
    let things = vec![comment.clone(), on_post.clone()];
    let web = Web::start(old_reddit([("/user/reader/comments/", page)], things)).await;
    let page = client().account_page("reader", "t1", &session(), None, 0, 25).await.unwrap();
    assert_eq!(page.after.as_deref(), Some("t1_x"));
    assert_eq!(page.items, [thing("t1_x", json!({ "link_id": "t3_p1", "link": on_post["data"] }))]);
    let urls = [
        "https://old.reddit.com/user/reader/comments/?limit=25",
        "https://old.reddit.com/api/info.api?id=t1_x",
        "https://old.reddit.com/api/info.api?id=t3_p1",
    ];
    assert_eq!(web.urls(), urls);
}

#[tokio::test]
async fn reads_no_account_page_after_a_refusal_and_asks_nothing_for_another_kind_or_a_bad_name() {
    let web = Web::start(|_| Reply::blocked()).await;
    logged("warn");
    assert!(client().account_page("reader", "t1", &token(), None, 0, 25).await.is_none());
    web.answer(unexpected);
    for (account, kind, credential) in
        [("reader", "t5", token()), ("../api", "t1", token()), ("reader", "t1", Credential::default())]
    {
        assert!(client().account_page(account, kind, &credential, None, 0, 25).await.is_none());
    }
    assert!(web.sent().is_empty());
}

#[tokio::test]
async fn every_request_finds_nothing_after_network_errors_and_block_pages() {
    let web = Web::start(unexpected).await;
    logged("warn");
    for failure in [Reply::failed("fetch failed"), Reply::blocked()] {
        web.answer(move |_| failure.clone());
        let (reddit, options, access) = (client(), none(), signed_out());
        let failed = [
            ("submissions", reddit.submissions("hot", "test", &options, &access).await.is_none()),
            ("subreddit", reddit.subreddit("test", &access).await.is_none()),
            ("submission_comments", reddit.submission_comments("post1", &options, &access).await.is_none()),
            ("comment_thread", reddit.comment_thread("post1", "c1", &options, &access).await.is_none()),
            ("more_comments", reddit.more_comments("post1", &ids(&["c1"]), "", &access).await.is_none()),
            ("search_submissions", reddit.search_submissions("gpu", &options, &access).await.is_none()),
            ("search_subreddits", reddit.search_subreddits("gpu", &options, &access).await.is_none()),
            ("search_all", reddit.search_all("gpu", "test", &options, &access).await.is_none()),
            ("saved_things", reddit.saved_things(&ids(&["t3_post1", "t1_c1"]), &access).await.is_none()),
        ];
        for (name, failed) in failed {
            assert!(failed, "{name} found something");
        }
    }
}

fn refusal(message: &str, status: u16) -> Result<Written, WriteError> {
    Err(WriteError { message: message.into(), status })
}

fn vote() -> Params {
    Params::from([("id", "t3_a"), ("dir", "1")])
}

#[tokio::test]
async fn writes_need_the_readers_own_credential() {
    let web = Web::start(|_| Reply::json(json!({}))).await;
    for credential in [Credential::default(), Credential { authorization: None, cookie: Some("\n".into()) }] {
        let expected = refusal("Save your own Reddit credential in Preferences.", 403);
        assert_eq!(client().write("vote", &vote(), &credential).await, expected);
    }
    assert!(web.sent().is_empty());
}

#[tokio::test]
async fn writes_are_sent_once_and_unconfirmed_when_the_answer_never_comes_or_cant_be_read() {
    let web = Web::start(unexpected).await;
    logged("warn");
    for answer in
        [Reply::failed("The socket connection was closed unexpectedly"), Reply::new(200, "<html>not JSON</html>")]
    {
        web.answer(move |_| answer.clone());
        let expected = refusal("Reddit did not confirm the action. Check Reddit before trying again.", 502);
        assert_eq!(client().write("submit", &Params::from([("title", "Once")]), &token()).await, expected);
        let sent = web.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].method.as_str(), sent[0].url.path()), ("POST", "/api/submit"));
    }
}

#[tokio::test]
async fn writes_stop_at_a_session_cookie_reddit_doesnt_accept() {
    let web = Web::start(unexpected).await;
    logged("warn");
    for answer in [Reply::new(403, "Forbidden"), Reply::json(json!({ "data": { "modhash": "not\nsafe" } }))] {
        web.answer(move |_| answer.clone());
        let expected = refusal("Reddit did not accept your session cookie. Update it in Preferences.", 403);
        assert_eq!(client().write("vote", &vote(), &session()).await, expected);
        assert_eq!(web.targets(), ["/api/me.json"]);
    }
}

#[tokio::test]
async fn an_answer_with_nothing_in_it_will_do_for_a_vote_but_not_for_a_post() {
    let _web = Web::start(|_| Reply::new(204, "")).await;
    logged("warn");
    assert_eq!(client().write("vote", &vote(), &token()).await, Ok(Written::default()));
    let posted = client().write("submit", &Params::from([("title", "A")]), &token()).await;
    assert_eq!(posted.unwrap_err().status, 502);
}

#[tokio::test]
async fn writes_repeat_only_an_error_code_of_reddits_never_other_text_it_sends() {
    let web = Web::start(unexpected).await;
    logged("warn");
    for (code, message) in [
        ("SUBREDDIT_NOEXIST", "Reddit declined the action (SUBREDDIT_NOEXIST)."),
        ("<b>Sign in again</b>", "Reddit declined the action."),
    ] {
        web.answer(move |_| Reply::json(json!({ "json": { "errors": [[code, "text", "field"]] } })));
        let answer = client().write("submit", &Params::from([("title", "A")]), &token()).await;
        assert_eq!(answer, refusal(message, 422));
    }
}
