//! Draws pages from what a test describes: reddont's own types, filled from
//! JSON with the names the first templates used.
use reddont::db::User;
use reddont::geddit::Account;
use reddont::js::parse_int;
use reddont::utils::assets::Assets;
use reddont::utils::reddit_listing::{FeedQuery, Listing};
use reddont::utils::reddit_search::parse_search_query;
use reddont::views::{Comments, Feed, Page, PostSearch, SignIn, Thread, ViewQuery};
use serde_json::Value;
use std::sync::Arc;

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|item| item.as_str().map(String::from)).collect()
}

fn is_on(value: &Value) -> bool {
    reddont::js::truthy(value)
}

fn field(value: &Value, name: &str) -> Option<String> {
    value[name].as_str().map(String::from)
}

fn user(user: &Value) -> Option<User> {
    user.is_object().then(|| User {
        username: field(user, "username").unwrap_or_default(),
        theme_preference: field(user, "themePreference"),
        infinite_scroll: is_on(&user["infiniteScroll"]),
        high_res_thumbnails: is_on(&user["highResThumbnails"]),
        show_nsfw_thumbnails: is_on(&user["showNsfwThumbnails"]),
        use_classic_layout: is_on(&user["useClassicLayout"]),
        enable_saving: is_on(&user["enableSaving"]),
        // On unless a test turns it off, as for a new account.
        follow_reddit_collapse: user.get("followRedditCollapse").is_none_or(is_on),
        ..User::default()
    })
}

fn page(locals: &Value) -> Page {
    let query = &locals["query"];
    let account = field(locals, "redditAccount");
    Page {
        assets: Arc::new(Assets::new(Vec::new())),
        theme: field(locals, "theme"),
        csrf: field(locals, "csrfToken").unwrap_or_default(),
        user: user(&locals["user"]),
        query: ViewQuery { view: field(query, "view"), sort: field(query, "sort"), t: field(query, "t") },
        can_write: is_on(&locals["canWrite"]),
        proxy_media: is_on(&locals["proxyMedia"]),
        account: account.map(|name| Account { name, post_karma: None, comment_karma: None }),
        subscriptions: strings(&locals["navSubscriptions"]),
        saved: strings(&locals["saved"]).into_iter().collect(),
    }
}

fn items(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

/// Searches are given as their query.
pub fn render(view: &str, locals: Value) -> String {
    let locals = &locals;
    let page = page(locals);
    let query = &locals["query"];
    let current_url = locals["currentUrl"].as_str().unwrap_or("/");
    let subscribed = strings(&locals["subscribedSubs"]);
    let markup = match view {
        "index" | "posts-partial" => {
            let is_page = view == "index";
            let (posts, after) = if is_page {
                (&locals["posts"]["posts"], field(&locals["posts"], "after"))
            } else {
                (&locals["posts"], field(locals, "after"))
            };
            let listing = Listing { after, items: items(posts), expires_at: None };
            let recent_only = is_on(&locals["recentOnly"]);
            let count = query["count"].as_str().and_then(parse_int).unwrap_or(0);
            let feed = Feed {
                subreddit: locals["subreddit"].as_str().unwrap_or(""),
                is_home: is_on(&locals["isHomePage"]),
                recent_only,
                listing: &listing,
                about: &locals["about"],
                query: &FeedQuery {
                    sort: field(query, "sort").unwrap_or_else(|| "hot".into()),
                    t: field(query, "t").unwrap_or_else(|| if recent_only { "week" } else { "all" }.into()),
                    view: page.view().into(),
                    after: field(query, "after"),
                    count,
                },
                is_subscribed: is_on(&locals["isSubbed"]),
                subscribed: &subscribed,
                current_url,
            };
            if is_page { feed.page(&page) } else { feed.fragment(&page) }
        }
        "comments" => {
            let comments = items(&locals["data"]["comments"]);
            let thread = Thread {
                post: &locals["data"]["post"],
                comments: &comments,
                sort: "confidence",
                is_subscribed: is_on(&locals["isSubbed"]),
                account: locals["redditAccount"].as_str(),
                from: locals["from"].as_str(),
            };
            thread.page(&page)
        }
        "comments_fragment" => {
            let comments = Comments {
                page: &page,
                post_id: locals["parent_id"].as_str().unwrap_or(""),
                sort: "confidence",
                account: locals["redditAccount"].as_str(),
                locked: false,
            };
            comments.list(&items(&locals["comments"]), 0)
        }
        "post-search" => {
            let (posts, communities) = (items(&locals["items"]), items(&locals["communities"]));
            let found = PostSearch {
                search: &parse_search_query(&locals["search"]),
                items: &posts,
                after: locals["after"].as_str(),
                communities: &communities,
                message: locals["message"].as_str(),
                subscribed: &subscribed,
                current_url,
            };
            found.page(&page)
        }
        "search" => page.search_page(&parse_search_query(&locals["search"])),
        "subs" => page.subscriptions_page(is_on(&locals["canSync"])),
        "media" => page.media_page(locals["url"].as_str().unwrap_or("")),
        "login" => {
            let form = SignIn {
                message: locals["message"].as_str(),
                sso: is_on(&locals["oidcEnabled"]),
                redirect: locals["redirect"].as_str(),
            };
            form.page(&page)
        }
        _ => panic!("there is no page {view}"),
    };
    markup.into_string()
}
