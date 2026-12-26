//! Feeds of posts, and single pictures.
use super::{refuse, single_community, unavailable};
use crate::auth::{Session, authenticate};
use crate::browser_listing;
use crate::js::{NULL, parse_json, show_number};
use crate::reddit_auth::Access;
use crate::utils::reddit_html::{decode_field, unescape_self_text};
use crate::utils::reddit_links::local_reddit_path;
use crate::utils::reddit_listing::{FeedQuery, Listing, is_recent_feed, parse_feed_query};
use crate::utils::safe_redirect::{FALLBACK, safe_redirect_target};
use crate::utils::sanitize_subreddit_path;
use crate::views::{Feed, FeedError, ViewQuery};
use crate::web::{Outcome, Reply, Request};
use serde_json::{Value, json};

const FEED: (&str, &str) = ("Feed unavailable", "this feed");

fn view_query(query: &FeedQuery) -> ViewQuery {
    ViewQuery { view: Some(query.view.clone()), sort: Some(query.sort.clone()), t: Some(query.t.clone()) }
}

async fn posts(
    session: &Session<'_>,
    subreddit: &str,
    query: &FeedQuery,
    access: &Access,
    recent_only: bool,
) -> Option<Listing> {
    let reddit = &session.request.app.reddit;
    let mut listing = browser_listing!(query, recent_only, |params| {
        reddit.submissions(&query.sort, subreddit, &params, access).await
    })?;
    listing.items.iter_mut().for_each(unescape_self_text);
    Some(listing)
}

/// A community's about.json record. Its sidebar's HTML is escaped the way
/// listings escape self-text; the desktop sidebar renders it.
async fn about(session: &Session<'_>, subreddit: &str, access: &Access) -> Value {
    // There's no such record for several communities together.
    if subreddit.contains('+') {
        return Value::Null;
    }
    let mut about = session.request.app.reddit.subreddit(subreddit, access).await.unwrap_or_default();
    decode_field(&mut about, "description_html");
    about
}

pub async fn home(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let subscriptions = request.app.db.subscriptions(session.user.id)?;
    // Home is a broad feed like all and popular, so it keeps their age cap.
    let query = parse_feed_query(&request.query, true);
    if subscriptions.is_empty() {
        return Ok(Reply::redirect(&format!("/r/all?{}", query.params().encode())));
    }
    // The communities stay out of the address.
    let subreddit = subscriptions.join("+");
    let access = session.access()?;
    let Some(listing) = posts(&session, &subreddit, &query, &access, true).await else {
        return unavailable(&session, &access, FEED, None).await;
    };
    let feed = Feed {
        subreddit: &subreddit,
        is_home: true,
        recent_only: true,
        listing: &listing,
        about: &NULL,
        query: &query,
        is_subscribed: false,
        subscribed: &session.subscribed()?,
        current_url: &request.url,
    };
    Ok(Reply::page(feed.page(&session.page(view_query(&query)).await?)))
}

pub async fn community(request: &Request, name: &str) -> Outcome {
    let session = authenticate(request).await?;
    let subreddit = sanitize_subreddit_path(name);
    if subreddit.is_empty() {
        return Err(refuse(400, "Invalid subreddit"));
    }
    let recent_only = is_recent_feed(&subreddit);
    let query = parse_feed_query(&request.query, recent_only);
    let is_subscribed = !subreddit.contains('+') && request.app.db.is_subscribed(session.user.id, &subreddit)?;
    let access = session.access()?;
    let (listing, about) =
        tokio::join!(posts(&session, &subreddit, &query, &access, recent_only), about(&session, &subreddit, &access));
    let Some(listing) = listing else { return unavailable(&session, &access, FEED, None).await };
    let feed = Feed {
        subreddit: &subreddit,
        is_home: false,
        recent_only,
        listing: &listing,
        about: &about,
        query: &query,
        is_subscribed,
        subscribed: &session.subscribed()?,
        current_url: &request.url,
    };
    Ok(Reply::page(feed.page(&session.page(view_query(&query)).await?)))
}

/// The next posts, for infinite scroll.
pub async fn more_posts(request: &Request, name: &str) -> Outcome {
    let session = authenticate(request).await?;
    let is_home = name == "home";
    let subreddit = if is_home {
        let subscriptions = request.app.db.subscriptions(session.user.id)?;
        let names: Vec<String> = subscriptions.iter().filter_map(|name| single_community(name)).collect();
        if names.is_empty() { "all".into() } else { names.join("+") }
    } else {
        sanitize_subreddit_path(name)
    };
    if subreddit.is_empty() {
        return Ok(Reply::json(&json!({ "error": "Invalid subreddit" })).with_status(400));
    }
    let recent_only = is_home || is_recent_feed(&subreddit);
    let query = parse_feed_query(&request.query, recent_only);
    let access = session.access()?;
    let Some(listing) = posts(&session, &subreddit, &query, &access, recent_only).await else {
        let error = FeedError {
            title: FEED.0,
            subject: FEED.1,
            missing_auth: !access.is_authenticated(),
            retry_url: &safe_redirect_target(request.param("currentUrl"), FALLBACK),
            reddit_url: None,
        };
        let html = error.fragment().into_string();
        let answer = json!({ "error": "upstream_error", "html": html, "after": null });
        return Ok(Reply::json(&answer).with_status(502));
    };
    let feed = Feed {
        subreddit: &subreddit,
        is_home,
        recent_only,
        listing: &listing,
        about: &NULL,
        query: &query,
        is_subscribed: false,
        subscribed: &session.subscribed()?,
        current_url: request.param("currentUrl").unwrap_or(&request.url),
    };
    let html = feed.fragment(&session.fragment(view_query(&query))?).into_string();
    // When the first of the posts turns too old for a recent feed.
    let expires_at = listing.expires_at.and_then(|time| parse_json(show_number(time).as_bytes()));
    Ok(Reply::json(&json!({
        "html": html,
        "after": listing.after,
        "empty": listing.items.is_empty(),
        "expiresAt": expires_at,
    })))
}

/// A Reddit share link, as comments and posts link them, opens its post here
/// once Reddit says which post it is, or on Reddit if not.
pub async fn share_link(request: &Request, name: &str, share_id: &str) -> Outcome {
    let _session = authenticate(request).await?;
    let is_share_id = (1..=32).contains(&share_id.len()) && share_id.bytes().all(|b| b.is_ascii_alphanumeric());
    let Some(subreddit) = single_community(name).filter(|_| is_share_id) else {
        return Err(refuse(400, "Invalid share link"));
    };
    let permalink = request.app.reddit.resolve_share_link(&subreddit, share_id).await;
    let local = permalink.and_then(|permalink| local_reddit_path(&permalink));
    let target = local.filter(|path| path.starts_with("/comments/"));
    Ok(Reply::redirect(&target.unwrap_or_else(|| format!("https://www.reddit.com/r/{subreddit}/s/{share_id}"))))
}

pub async fn media(request: &Request, url: &str) -> Outcome {
    let session = authenticate(request).await?;
    Ok(Reply::page(session.fragment(ViewQuery::default())?.media_page(url)))
}
