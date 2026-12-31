//! The addresses reddont answers, and what answers them.
mod accounts;
pub mod api;
mod feeds;
mod listings;
mod oidc;
mod reddit;
mod search;
mod sign_in;
mod threads;

use crate::auth::Session;
use crate::geddit;
use crate::reddit_auth::Access;
use crate::utils::safe_redirect::{FALLBACK, safe_redirect_target};
use crate::views::{FeedError, ViewQuery};
use crate::web::decode_path;
use crate::web::{Halt, Outcome, Reply, Request};

/// Answers a browser's request, once it has passed the checks all of them take.
pub async fn answer(request: &Request) -> Outcome {
    let path = request.path();
    // A path may end in one slash.
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let parts: Vec<&str> = trimmed.split('/').skip(1).collect();
    let lower: Vec<String> = parts.iter().map(|part| part.to_lowercase()).collect();
    let lower: Vec<&str> = lower.iter().map(String::as_str).collect();
    let part = |index: usize| decode_path(parts[index]);
    let not_found = || Ok(Reply::not_found(request.method.as_str(), path));
    if parts.iter().any(|part| part.is_empty()) && lower.first() != Some(&"media") {
        return not_found();
    }

    match (request.method.as_str(), &lower[..]) {
        ("GET" | "HEAD", route) => match route {
            [] => feeds::home(request).await,
            ["r", _] => feeds::community(request, &part(1)?).await,
            ["r", _, "s", _] => feeds::share_link(request, &part(1)?, &part(3)?).await,
            ["api", "r", _, "posts"] => feeds::more_posts(request, &part(2)?).await,
            ["comments", _] => threads::post(request, &part(1)?).await,
            ["comments", _, "comment", _] => threads::comment(request, &part(1)?, &part(3)?).await,
            ["subs"] => listings::subscriptions(request).await,
            ["subscribe-sync"] => listings::compare_with_reddit(request).await,
            ["search"] => search::page(request).await,
            ["sub-search"] => search::communities(request).await,
            ["post-search"] => search::posts(request).await,
            ["saved"] => listings::saved(request).await,
            ["user", _, "submitted" | "comments"] => {
                listings::history(request, &part(1)?, parts[2] == "comments").await
            }
            ["dashboard"] => accounts::dashboard(request).await,
            ["users", _, "edit"] => accounts::edit_page(request, &part(1)?).await,
            ["users", _, "delete"] => accounts::delete_page(request, &part(1)?).await,
            ["media", ..] if path.len() > "/media".len() => {
                feeds::media(request, &decode_path(&path["/media/".len()..])?).await
            }
            ["register"] => sign_in::register_page(request),
            ["login"] => sign_in::page(request).await,
            ["logout"] => Ok(sign_in::sign_out(request)),
            ["auth", "oidc", "login"] => oidc::start(request),
            ["auth", "oidc", "callback"] => oidc::callback(request).await,
            ["offline"] => sign_in::offline(request),
            ["reddit", ..] => reddit::answer(request, &lower[1..], &parts[1..]).await,
            _ => not_found(),
        },
        ("POST", route) => match route {
            ["comments", _, "more"] => threads::more(request, &part(1)?).await,
            ["api-key", "regenerate"] => accounts::regenerate_key(request).await,
            ["api-key", "revoke"] => accounts::revoke_key(request).await,
            ["update-preferences"] => accounts::update_preferences(request).await,
            ["create-invite"] => accounts::create_invite(request).await,
            ["delete-invite", _] => accounts::delete_invite(request, &part(1)?).await,
            ["users", _, "edit"] => accounts::edit(request, &part(1)?).await,
            ["users", _, "delete"] => accounts::delete(request, &part(1)?).await,
            ["register"] => sign_in::register(request).await,
            ["login"] => sign_in::submit(request).await,
            ["save"] => listings::save(request).await,
            ["unsave"] => listings::unsave(request).await,
            ["subscribe"] => listings::subscribe(request).await,
            ["unsubscribe"] => listings::unsubscribe(request).await,
            ["unsubscribe-all"] => listings::unsubscribe_all(request).await,
            ["subscribe-bulk"] => listings::subscribe_bulk(request).await,
            ["subscribe-sync"] => listings::sync(request).await,
            ["reddit", ..] => reddit::answer(request, &lower[1..], &parts[1..]).await,
            _ => not_found(),
        },
        _ => not_found(),
    }
}

/// Where to go after signing in, from ?redirect= or the older ?direct=.
fn requested_redirect(request: &Request) -> String {
    let asked = request.param("redirect").or_else(|| request.param("direct"));
    safe_redirect_target(asked, FALLBACK)
}

/// The community a path or form names, when it's a single one.
fn single_community(name: &str) -> Option<String> {
    Some(crate::utils::sanitize_subreddit_path(name)).filter(|name| !name.is_empty() && !name.contains('+'))
}

fn thing_id(id: &str) -> Option<&str> {
    geddit::sanitize_thing_id(id)
}

/// The page to show when Reddit doesn't answer. `what` is the page's title and
/// what it couldn't load.
async fn unavailable(session: &Session<'_>, access: &Access, what: (&str, &str), reddit_url: Option<&str>) -> Outcome {
    let request = session.request;
    let retry_url = safe_redirect_target(Some(&request.url), FALLBACK);
    let error = FeedError {
        title: what.0,
        subject: what.1,
        missing_auth: !access.is_authenticated(),
        retry_url: &retry_url,
        reddit_url,
    };
    let page = session.page(request.view_query()).await?;
    Ok(Reply::page(error.page(&page)).with_status(502))
}

/// The view and count a listing's address asks for.
fn card_or_compact(request: &Request) -> ViewQuery {
    let view = if request.param("view") == Some("card") { "card" } else { "compact" };
    ViewQuery { view: Some(view.into()), ..ViewQuery::default() }
}

/// Runs a database change, logging why it failed.
fn logged<T>(change: crate::db::Result<T>, what: &str) -> Option<T> {
    change.map_err(|error| crate::error!(what, error.to_string())).ok()
}

/// A refusal, as a reply that ends the request.
fn refuse(status: u16, message: &str) -> Halt {
    Reply::text(status, message).into()
}
