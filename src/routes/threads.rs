//! A post with its comments, and parts of a thread.
use super::{refuse, thing_id, unavailable};
use crate::auth::authenticate;
use crate::js::{Json, number, show};
use crate::params::Params;
use crate::utils::reddit_comments::{MORE_COMMENTS_LIMIT, comment_sort, expand_more_comments};
use crate::utils::reddit_html::{unescape_comment, unescape_submission};
use crate::utils::safe_redirect::safe_redirect_target;
use crate::views::{Comments, Thread, ViewQuery};
use crate::web::{Outcome, Reply, Request};
use serde_json::json;

const COMMENTS: (&str, &str) = ("Comments unavailable", "these comments");
/// The largest whole number a browser counts exactly.
const MAX_COUNT: f64 = 9_007_199_254_740_991.0;

pub async fn post(request: &Request, id: &str) -> Outcome {
    let session = authenticate(request).await?;
    let id = thing_id(id).ok_or_else(|| refuse(400, "Invalid submission id"))?;
    let sort = comment_sort(request.param("sort"));
    let params = Params::from([("limit", "50"), ("sr_detail", "true"), ("sort", sort)]);
    let access = session.access()?;
    let (thread, account) =
        tokio::join!(request.app.reddit.submission_comments(id, &params, &access), session.account_name());
    let Some(mut thread) = thread else {
        let url = format!("https://www.reddit.com/comments/{id}/");
        return unavailable(&session, &access, COMMENTS, Some(&url)).await;
    };
    unescape_submission(&mut thread.submission);
    thread.comments.iter_mut().for_each(unescape_comment);
    let post = thread.submission.at("data");
    let community = show(post.at("subreddit")).to_lowercase();
    // Only a page of this site: the link would run a javascript: address.
    let from = safe_redirect_target(request.param("from"), "");
    let view = Thread {
        post,
        comments: &thread.comments,
        sort,
        is_subscribed: session.subscribed()?.contains(&community),
        account: account.as_deref(),
        from: Some(from.as_str()).filter(|from| !from.is_empty()),
    };
    Ok(Reply::page(view.page(&session.page(request.view_query()).await?)))
}

/// One comment's thread. Reddit answers 404 here for comments with the
/// 13-character IDs it introduced on 2026-10-21, so the page offers the thread
/// on Reddit itself.
pub async fn comment(request: &Request, post_id: &str, comment_id: &str) -> Outcome {
    let session = authenticate(request).await?;
    let Some((post_id, comment_id)) = thing_id(post_id).zip(thing_id(comment_id)) else {
        return Err(refuse(400, "Invalid comment thread identifiers"));
    };
    let sort = comment_sort(request.param("sort"));
    let params = Params::from([("limit", "50"), ("sort", sort)]);
    let access = session.access()?;
    let (thread, account) =
        tokio::join!(request.app.reddit.comment_thread(post_id, comment_id, &params, &access), session.account_name());
    let Some(mut thread) = thread else {
        let url = format!("https://www.reddit.com/comments/{post_id}/_/{comment_id}/");
        return unavailable(&session, &access, COMMENTS, Some(&url)).await;
    };
    thread.comments.iter_mut().for_each(unescape_comment);
    let page = session.page(ViewQuery::default()).await?;
    let comments = Comments { page: &page, post_id, sort, account: account.as_deref(), locked: false };
    Ok(Reply::page(comments.page(&thread.comments)))
}

fn is_id(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The comments behind "load more". A POST keeps long lists of hidden comments
/// out of addresses and proxies' header limits.
pub async fn more(request: &Request, id: &str) -> Outcome {
    let session = authenticate(request).await?;
    let (listed, parent) = (request.field("children"), request.field("parent_id"));
    let is_parent = match parent.split_once('_') {
        Some((kind, name)) if kind.eq_ignore_ascii_case("t1") => is_id(name),
        Some(("t3", name)) => name == id,
        _ => false,
    };
    if !is_id(id) || !is_parent || !listed.split(',').all(is_id) {
        return Err(refuse(400, "Invalid comment identifiers"));
    }
    let mut seen = std::collections::HashSet::new();
    let children: Vec<String> = listed.split(',').filter(|id| seen.insert(*id)).map(String::from).collect();
    let sort = comment_sort(Some(request.field("sort")));
    let access = session.access()?;
    let asked = &children[..children.len().min(MORE_COMMENTS_LIMIT)];
    let (things, account) =
        tokio::join!(request.app.reddit.more_comments(id, asked, sort, &access), session.account_name());
    let Some(things) = things else {
        return Err(refuse(502, "Unable to load comments. Please try again."));
    };
    let count = number(request.body.at("count"));
    let count = if count.is_nan() { 0.0 } else { count.min(MAX_COUNT) };
    let mut comments = expand_more_comments(&things, &children, parent, count.max(children.len() as f64));
    comments.iter_mut().for_each(unescape_comment);

    let inline = request.wants_json();
    let page =
        if inline { session.fragment(ViewQuery::default())? } else { session.page(ViewQuery::default()).await? };
    let view = Comments { page: &page, post_id: id, sort, account: account.as_deref(), locked: false };
    if !inline {
        return Ok(Reply::page(view.page(&comments)).not_stored());
    }
    let depth = comment_depth(request, 0);
    Ok(Reply::json(&json!({ "html": view.list(&comments, depth).into_string() })).not_stored())
}

/// How deep in its thread a posted form says its comments go.
pub fn comment_depth(request: &Request, least: usize) -> usize {
    let depth = number(request.body.at("depth"));
    if depth.is_nan() { least } else { (depth.clamp(0.0, 1000.0) as usize).max(least) }
}
