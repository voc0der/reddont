//! What reddont asks Reddit for. Sorts, communities, post and comment IDs and
//! search terms all come from the request, so whatever they hold, every request
//! must go to Reddit's hosts and to one of the endpoints reddont means to call.
//! What old reddit's pages name goes back to Reddit too, so only fullnames may
//! come out.
use super::{assembled, check};
use crate::support::assert_matches;
use crate::web::{Reply, Web};
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::select;
use reddont::geddit::Geddit;
use reddont::params::Params;
use reddont::reddit_auth::{Access, Credential, Way};
use reddont::upstream::Upstream;
use reddont::utils::reddit_page::read_listing_page;
use regex::Regex;

const HOSTS: [&str; 3] = ["www.reddit.com", "old.reddit.com", "oauth.reddit.com"];

/// Every endpoint reddont calls, as a request path. Communities and IDs hold
/// only the characters Reddit's names do.
fn endpoints() -> Regex {
    let community = r"(/r/[A-Za-z0-9_]+(\+[A-Za-z0-9_]+)*)?";
    let paths = [
        &format!(r"{community}/(best|hot|new|top|rising|controversial)(\.json|/)?"),
        r"/r/[A-Za-z0-9_]+/about(\.json)?",
        &format!(r"{community}/search(\.json)?"),
        r"/subreddits/search(\.json)?",
        r"/comments/[A-Za-z0-9_]+(/comment/[A-Za-z0-9_]+)?(\.json)?",
        r"/api/morechildren(\.json|\.api)?",
        r"/api/info(\.json|\.api)?",
        r"/api/v1/access_token",
        r"/api/(me\.json|v1/me)",
        r"/user/[A-Za-z0-9_-]+/(submitted|comments)/?",
    ];
    Regex::new(&format!("^({})$", paths.join("|"))).unwrap()
}

const PIECES: &[&str] =
    &["/", "..", ".", "%2e%2e", "%2f", "?", "#", "@", "\\", "+", "r/", "evil.com", "api", "v1", "me", "test", "abc123"];

/// Ordinary values and anything else: slashes, dot segments, encodings, hosts.
fn text() -> impl Strategy<Value = String> {
    prop_oneof![assembled(PIECES, 6), "[ -~]{0,24}"]
}

fn or_text(ordinary: &'static [&'static str]) -> impl Strategy<Value = String> {
    prop_oneof![select(ordinary).prop_map(String::from), text()]
}

fn id() -> impl Strategy<Value = String> {
    prop_oneof!["[a-z0-9]{1,13}", text()]
}

#[derive(Clone, Debug)]
struct Asked {
    sort: String,
    community: String,
    post: String,
    comment: String,
    children: Vec<String>,
    query: String,
    /// The credentials to use, each the fallback of the one before.
    credentials: Vec<Credential>,
}

fn credentials() -> impl Strategy<Value = Vec<Credential>> {
    let cookie = Credential { cookie: Some("reddit_session=fuzz".into()), authorization: None };
    let bearer = Credential { cookie: None, authorization: Some("Bearer fuzz".into()) };
    select(vec![vec![], vec![cookie.clone()], vec![bearer.clone()], vec![cookie, bearer]])
}

fn asked() -> impl Strategy<Value = Asked> {
    let sort = or_text(&["hot", "new", "top", "rising", "controversial", "best"]);
    let community = prop_oneof![
        or_text(&["all", "popular", "test", "test+other", "r/test"]),
        vec(text(), 0..=3).prop_map(|names| names.join("+")),
    ];
    let things = (id(), id(), vec(id(), 0..=3));
    (sort, community, things, text(), credentials()).prop_map(
        |(sort, community, (post, comment, children), query, credentials)| Asked {
            sort,
            community,
            post,
            comment,
            children,
            query,
            credentials,
        },
    )
}

/// Calls everything that reads from Reddit.
async fn ask(asked: &Asked) {
    let Asked { sort, community, post, comment, children, query, credentials } = asked;
    let reddit = Geddit::new(Upstream::new(true));
    let access = Access(credentials.iter().cloned().map(Way::Headers).collect());
    let sorted = Params::from([("sort", sort.as_str())]);
    let searched = Params::from([("restrict_sr", "on")]);
    let paged = Params::from([("after", query.as_str()), ("t", query)]);
    reddit.submissions(sort, community, &paged, &access).await;
    reddit.subreddit(community, &access).await;
    reddit.search_submissions(query, &sorted, &access).await;
    reddit.search_subreddits(query, &Params::new(), &access).await;
    reddit.search_all(query, community, &searched, &access).await;
    reddit.submission_comments(post, &sorted, &access).await;
    reddit.comment_thread(post, comment, &sorted, &access).await;
    reddit.more_comments(post, children, sort, &access).await;
    let (post, comment) = (format!("t3_{post}"), format!("t1_{comment}"));
    let saved: Vec<String> = [&post, &comment, query].into_iter().chain(children).cloned().collect();
    reddit.saved_things(&saved, &access).await;
    let credential = credentials.first().cloned().unwrap_or_default();
    reddit.account(&credential).await;
    reddit.account_page(query, "t1", &credential, Some(query), 1, 25).await;
    reddit.account_page(community, "t3", &credential, Some(&post), 0, 25).await;
}

#[test]
fn requests_go_only_to_reddits_hosts_and_the_endpoints_reddont_calls() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    // Refused, so each credential and its fallback is used.
    let web = runtime.block_on(Web::start(|_| Reply::blocked()));
    crate::support::logged("warn");
    let endpoints = endpoints();
    let cookie = Credential { cookie: Some("reddit_session=fuzz".into()), authorization: None };
    let ordinary = Asked {
        sort: "hot".into(),
        community: "../api/v1/me".into(),
        post: "abc".into(),
        comment: "def".into(),
        children: vec![],
        query: "x".into(),
        credentials: vec![],
    };
    let hostile = Asked {
        sort: "hot/../../api/v1/me".into(),
        community: "test".into(),
        post: "abc/../../api/v1/me".into(),
        comment: "%2e%2e".into(),
        children: vec!["a/b".into()],
        query: "q".into(),
        credentials: vec![cookie],
    };
    check("requests stay on Reddit's endpoints", vec![ordinary, hostile], asked(), |asked| {
        web.forget();
        runtime.block_on(ask(&asked));
        reddont::test_hooks::take_logs();
        let sent = web.sent();
        assert!(!sent.is_empty());
        for sent in sent {
            assert!(sent.url.scheme() == "https" && HOSTS.contains(&sent.host()), "{}", sent.url);
            assert!(endpoints.is_match(sent.url.path()), "{}", sent.url);
            // Saved things go out in the query: fullnames only.
            if sent.url.path().starts_with("/api/info") {
                assert_matches(&sent.param("id"), "^t[0-9]_[A-Za-z0-9_]+(,t[0-9]_[A-Za-z0-9_]+)*$");
            }
        }
    });
}

#[test]
fn old_reddits_pages_name_only_fullnames() {
    let value = || prop_oneof!["t[0-9]_[a-z0-9]{1,8}", "[ -~]{0,16}", "(?s).{0,8}"];
    let next = prop_oneof![
        value().prop_map(|after| {
            let after = form_urlencoded::byte_serialize(after.as_bytes()).collect::<String>();
            format!("https://old.reddit.com/r/test/?count=25&after={after}")
        }),
        "[ -~]{0,30}",
    ];
    let page = (vec((value(), value()), 0..=4), next).prop_map(|(things, next)| {
        let attribute = |raw: &str| raw.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
        let rows = things.iter().map(|(name, community)| {
            let (name, community) = (attribute(name), attribute(community));
            format!(r#"<div class="thing" data-fullname="{name}" data-subreddit-fullname="{community}"></div>"#)
        });
        let next = format!(r#"<a href="{}" rel="nofollow next">next</a>"#, attribute(&next));
        format!(r#"<div id="siteTable">{}<span class="next-button">{next}</span></div>"#, rows.collect::<String>())
    });
    check("pages give only fullnames", vec![], page, |html| {
        let listing = read_listing_page(&html).expect("the page is a listing");
        for name in listing.names.iter().chain(&listing.after) {
            assert_matches(name, "^t[135]_[a-z0-9]+$");
        }
        for (name, community) in &listing.communities {
            assert!(listing.names.contains(name));
            assert_matches(community, "^t5_[a-z0-9]+$");
        }
    });
}
