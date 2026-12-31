//! Searching for posts and communities.
use super::card_or_compact;
use crate::auth::authenticate;
use crate::params::Params;
use crate::utils::reddit_html::unescape_self_text;
use crate::utils::reddit_links::pasted_reddit_path;
use crate::utils::reddit_search::{parse_search_query, search_request_options};
use crate::views::{PostSearch, ViewQuery};
use crate::web::{Outcome, Reply, Request};

/// A note about what a search found.
fn found(count: Option<usize>) -> String {
    match count {
        None => "search failed, try again later".into(),
        Some(0) => "no results found".into(),
        Some(count) => format!("showing {count} results"),
    }
}

/// Sends a search for a link to Reddit to the same post, comment or community
/// here.
fn open_link(request: &Request, query: &str) -> Option<Reply> {
    let path = pasted_reddit_path(query)?;
    let view = if request.param("view") == Some("card") { "?view=card" } else { "" };
    Some(Reply::redirect(&format!("{path}{view}")))
}

pub async fn page(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let page = session.page(request.view_query()).await?;
    Ok(Reply::page(page.search_page(&parse_search_query(&request.query))))
}

pub async fn communities(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let Some(query) = request.param("q") else {
        return Ok(Reply::page(session.page(ViewQuery::default()).await?.community_search_page("", None)));
    };
    if let Some(reply) = open_link(request, query) {
        return Ok(reply);
    }
    let results = request.app.reddit.search_subreddits(query, &Params::new(), &session.access()?).await;
    let message = found(results.as_ref().map(|results| results.items.len()));
    let items = results.map(|results| results.items).unwrap_or_default();
    let page = session.page(request.view_query()).await?;
    Ok(Reply::page(page.community_search_page(query, Some((&items, &message)))))
}

pub async fn posts(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let search = parse_search_query(&request.query);
    if let Some(reply) = open_link(request, &search.q) {
        return Ok(reply);
    }
    let view = ViewQuery { view: card_or_compact(request).view, ..request.view_query() };
    if search.q.is_empty() {
        let empty = PostSearch {
            search: &search,
            items: &[],
            after: None,
            communities: &[],
            message: None,
            subscribed: &[],
            current_url: &request.url,
        };
        return Ok(Reply::page(empty.page(&session.page(view).await?)));
    }
    let access = session.access()?;
    let reddit = &request.app.reddit;
    let options = Params::from([("sr_detail", "true")]).merge(&search_request_options(&search));
    let results = async {
        if search.restrict {
            reddit.search_all(&search.q, &search.subreddit, &options, &access).await
        } else {
            reddit.search_submissions(&search.q, &options, &access).await
        }
    };
    // Like old reddit, the first page of a site-wide search also lists the
    // subreddits that match.
    let communities = async {
        if search.restrict || !search.after.is_empty() {
            return None;
        }
        let options = Params::from([("limit", "3")]).with("include_over_18", search.nsfw.to_string());
        reddit.search_subreddits(&search.q, &options, &access).await
    };
    let (results, communities) = tokio::join!(results, communities);
    let message = found(results.as_ref().map(|results| results.items.len()));
    let mut results = results.unwrap_or_default();
    results.items.iter_mut().for_each(unescape_self_text);
    let found = PostSearch {
        search: &search,
        items: &results.items,
        after: results.after.as_deref().filter(|after| !after.is_empty()),
        communities: &communities.unwrap_or_default().items,
        message: Some(&message),
        subscribed: &session.subscribed()?,
        current_url: &request.url,
    };
    Ok(Reply::page(found.page(&session.page(view).await?)))
}
