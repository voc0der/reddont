//! What the reader keeps: subscriptions, saves, and their own posts and
//! comments on Reddit.
use super::{card_or_compact, logged, refuse, single_community, unavailable};
use crate::auth::{Session, authenticate};
use crate::js::{Json, now_seconds, parse_int};
use crate::reddit_auth::{Access, Way, own_credential};
use crate::utils::is_fullname;
use crate::utils::reddit_html::{unescape_comment, unescape_self_text};
use crate::views::{History, Saved, SavedPage};
use crate::web::{Halt, Outcome, Reply, Request};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const PAGE_SIZE: usize = 25;

fn unescape(thing: &mut Value) {
    if thing.at("kind") == "t1" { unescape_comment(thing) } else { unescape_self_text(thing) }
}

fn count(request: &Request) -> usize {
    request.param("count").and_then(parse_int).and_then(|count| usize::try_from(count).ok()).unwrap_or(0)
}

pub async fn subscriptions(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let can_sync = own_credential(&session.user).is_some();
    Ok(Reply::page(session.page(request.view_query()).await?.subscriptions_page(can_sync)))
}

/// The account's saves, most recent first. Pages continue after a save's row,
/// so unsaving while paging skips nothing.
pub async fn saved(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    if !session.user.enable_saving {
        return Ok(Reply::redirect("/dashboard?message=saving-off"));
    }
    let after = request.param("after").and_then(parse_int).filter(|row| *row > 0 && *row < i64::MAX);
    let mut rows = request.app.db.saves_before(session.user.id, after.unwrap_or(i64::MAX), PAGE_SIZE + 1)?;
    let has_more = rows.len() > PAGE_SIZE;
    rows.truncate(PAGE_SIZE);
    let names: Vec<String> = rows.iter().map(|(_, name)| name.clone()).collect();

    let access = session.access()?;
    let things =
        if names.is_empty() { Some(Vec::new()) } else { request.app.reddit.saved_things(&names, &access).await };
    let Some(mut things) = things else {
        let what = ("Saved posts and comments unavailable", "your saved posts and comments");
        return unavailable(&session, &access, what, None).await;
    };
    things.iter_mut().for_each(unescape);
    let mut by_name: HashMap<String, Value> = things
        .into_iter()
        .filter_map(|mut thing| Some((thing.at("data").text("name")?.to_string(), thing["data"].take())))
        .collect();
    // What Reddit no longer returns keeps its place, so it can be unsaved.
    let saves: Vec<Saved> = names.into_iter().map(|name| Saved { thing: by_name.remove(&name), name }).collect();
    let view = SavedPage {
        saves: &saves,
        after: rows.last().filter(|_| has_more).map(|(row, _)| *row),
        count: if after.is_some() { count(request) } else { 0 },
        subscribed: &session.subscribed()?,
        current_url: &request.url,
    };
    Ok(Reply::page(view.page(&session.page(card_or_compact(request)).await?)))
}

/// The posts or comments of the Reddit account the reader writes as. They're
/// read with that account's credential, so any other account's are not found.
pub async fn history(request: &Request, name: &str, comments: bool) -> Outcome {
    let session = authenticate(request).await?;
    let not_found = || Ok(Reply::not_found(request.method.as_str(), request.path()));
    let Some(credential) = session.credential.clone() else { return not_found() };
    let access = Access(vec![Way::Headers(credential.clone())]);
    let what = if comments { ("Comments unavailable", "your comments") } else { ("Posts unavailable", "your posts") };
    let Some(account) = session.account_name().await else {
        return unavailable(&session, &access, what, None).await;
    };
    if !account.eq_ignore_ascii_case(name) {
        return not_found();
    }
    let after = request.param("after").filter(|after| is_fullname(after, &["t1", "t3"]));
    let count = if after.is_some() { count(request) } else { 0 };
    let kind = if comments { "t1" } else { "t3" };
    let page = request.app.reddit.account_page(&account, kind, &credential, after, count as i64, PAGE_SIZE).await;
    let Some(mut listing) = page else { return unavailable(&session, &access, what, None).await };
    listing.items.iter_mut().for_each(unescape);
    let view = History {
        account: &account,
        comments,
        items: &listing.items,
        after: listing.after.as_deref().filter(|after| !after.is_empty()),
        count,
        subscribed: &session.subscribed()?,
        current_url: &request.url,
    };
    Ok(Reply::page(view.page(&session.page(card_or_compact(request)).await?)))
}

/// What to save, by fullname: t3_ and a post's ID, or t1_ and a comment's.
/// Reddit's IDs are lowercase, so a saved name matches what Reddit sends back.
fn saved_name(session: &Session) -> Result<String, Halt> {
    if !session.user.enable_saving {
        return Err(refuse(403, "Saving is turned off"));
    }
    let name = session.request.field("id").trim().to_lowercase();
    if !is_fullname(&name, &["t1", "t3"]) || name.len() > 23 {
        return Err(refuse(400, "Invalid post or comment"));
    }
    Ok(name)
}

/// Asking for the state it's already in succeeds too, so a page left open in
/// another tab still ends up showing the right label.
pub async fn save(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let name = saved_name(&session)?;
    let saved = request.app.db.save(session.user.id, &name, now_seconds());
    Ok(match logged(saved, "Error saving") {
        Some(()) => Reply::text(200, "Saved"),
        None => Reply::text(500, "Failed to save"),
    })
}

pub async fn unsave(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let name = saved_name(&session)?;
    Ok(match logged(request.app.db.unsave(session.user.id, &name), "Error unsaving") {
        Some(()) => Reply::text(200, "Unsaved"),
        None => Reply::text(500, "Failed to unsave"),
    })
}

fn posted_community(request: &Request) -> Result<String, Halt> {
    single_community(request.field("subreddit")).ok_or_else(|| refuse(400, "Invalid subreddit"))
}

pub async fn subscribe(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let name = posted_community(request)?;
    if request.app.db.is_subscribed(session.user.id, &name)? {
        return Err(refuse(400, "Already subscribed to this subreddit"));
    }
    request.app.db.subscribe(session.user.id, &name)?;
    Ok(Reply::text(201, "Subscribed successfully"))
}

pub async fn unsubscribe(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let name = posted_community(request)?;
    if !request.app.db.is_subscribed(session.user.id, &name)? {
        return Err(refuse(400, "Subscription not found"));
    }
    request.app.db.unsubscribe(session.user.id, &name)?;
    Ok(Reply::text(200, "Unsubscribed successfully"))
}

pub async fn unsubscribe_all(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let removed = request.app.db.unsubscribe_all(session.user.id);
    Ok(match logged(removed, "Error removing all subscriptions") {
        Some(count) => Reply::json(&json!({ "message": "All subscriptions removed", "count": count })),
        None => Reply::text(500, "Failed to remove subscriptions"),
    })
}

pub async fn subscribe_bulk(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let names = request.body.items("subreddits");
    if names.is_empty() {
        let error = json!({ "error": "Invalid request: subreddits must be a non-empty array" });
        return Ok(Reply::json(&error).with_status(400));
    }
    let (mut added, mut skipped, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    let db = &request.app.db;
    for listed in names {
        let Some(name) = listed.as_str().and_then(single_community) else {
            failed.push(listed.clone());
            continue;
        };
        let change = db.is_subscribed(session.user.id, &name).and_then(|is_subscribed| {
            if !is_subscribed {
                db.subscribe(session.user.id, &name)?;
            }
            Ok(is_subscribed)
        });
        match logged(change, "Error subscribing to subreddit") {
            Some(true) => skipped.push(json!(name)),
            Some(false) => added.push(json!(name)),
            None => failed.push(json!(name)),
        }
    }
    Ok(Reply::json(&json!({ "added": added, "skipped": skipped, "failed": failed })))
}

/// How the reader's subscriptions differ from their own Reddit account's, for
/// them to choose what happens to the difference. This only reads, so it works
/// in read-only mode too.
pub async fn compare_with_reddit(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let Some(credential) = own_credential(&session.user) else {
        return Err(refuse(403, "Save your own Reddit session cookie or bearer token in Preferences first."));
    };
    let Some(listed) = request.app.reddit.account_subscriptions(&credential).await else {
        let message =
            "Reddit didn't send your subscriptions. Check your credential in Preferences, or try again later.";
        return Err(refuse(502, message));
    };
    let on_reddit: Vec<String> = listed.iter().filter_map(|name| single_community(name)).collect();
    // Matching an empty list would remove everything here.
    if on_reddit.is_empty() {
        return Err(refuse(404, "Your Reddit account has no subscriptions to sync."));
    }
    let here = request.app.db.subscriptions_by_name(session.user.id)?;
    let only_in = |names: &[String], others: &[String]| -> Vec<String> {
        let others: HashSet<String> = others.iter().map(|name| name.to_lowercase()).collect();
        let mut only: Vec<String> =
            names.iter().filter(|name| !others.contains(&name.to_lowercase())).cloned().collect();
        only.sort_by_key(|name| name.to_lowercase());
        only
    };
    let difference = json!({
        "count": here.len(), "missing": only_in(&on_reddit, &here), "extra": only_in(&here, &on_reddit),
    });
    Ok(Reply::json(&difference).not_stored())
}

/// Makes the changes the reader chose from that difference.
pub async fn sync(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let names = |field: &str| -> Vec<String> {
        request.body.items(field).iter().filter_map(|name| single_community(name.as_str()?)).collect()
    };
    let changed = request.app.db.change_subscriptions(session.user.id, &names("add"), &names("remove"));
    Ok(match logged(changed, "Error syncing subscriptions") {
        Some((added, removed)) => Reply::json(&json!({ "added": added, "removed": removed })),
        None => Reply::text(500, "Failed to sync subscriptions. Nothing was changed."),
    })
}
