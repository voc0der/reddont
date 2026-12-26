//! Sessions: a signed token in a cookie names the account, and the database
//! says what it may do.
use crate::cookies::Cookie;
use crate::crypto::{TokenError, sign_token, verify_token};
use crate::db::User;
use crate::env;
use crate::ip::{is_loopback, unmap};
use crate::js::{Json, encode_form, now_seconds, truthy};
use crate::reddit_account::Lookup;
use crate::reddit_auth::{Access, Credential, write_credential};
use crate::views::{Page, ViewQuery};
use crate::web::{Halt, Reply, Request};
use axum::http::Method;
use serde_json::json;
use std::time::Duration;

const SESSION_LIFETIME: Duration = Duration::from_secs(5 * 24 * 60 * 60);
/// How long a page waits for the Reddit account whose karma its header shows.
const HEADER_ACCOUNT_WAIT: Duration = Duration::from_secs(2);
/// OIDC tokens are refreshed this long before they expire, in seconds.
const REFRESH_EARLY: i64 = 300;

/// What a request's session cookie says.
pub enum SignedIn {
    Missing,
    Expired,
    Invalid(TokenError),
    /// The account has since been deleted.
    MissingUser,
    DatabaseError(rusqlite::Error),
    User(Box<User>),
}

pub fn read_session(request: &Request) -> SignedIn {
    let Some(token) = request.cookies.get(Cookie::Auth) else { return SignedIn::Missing };
    let claims = match verify_token(token, request.app.session_key.as_bytes(), now_seconds()) {
        Ok(claims) => claims,
        Err(TokenError::Expired) => return SignedIn::Expired,
        Err(error) => return SignedIn::Invalid(error),
    };
    let db = &request.app.db;
    let user = match (claims.at("id"), claims.at("username").as_str()) {
        (id, _) if truthy(id) => id.as_i64().map_or(Ok(None), |id| db.user(id)),
        (_, Some(username)) => db.user_named(username),
        _ => Ok(None),
    };
    match user {
        Ok(Some(user)) => SignedIn::User(Box::new(user)),
        Ok(None) => SignedIn::MissingUser,
        Err(error) => SignedIn::DatabaseError(error),
    }
}

/// Signs the browser in to an account.
pub fn sign_in(request: &Request, username: &str, user_id: i64) {
    let now = now_seconds();
    let claims =
        json!({ "username": username, "id": user_id, "iat": now, "exp": now + SESSION_LIFETIME.as_secs() as i64 });
    let token = sign_token(&claims, request.app.session_key.as_bytes());
    request.set_cookie(Cookie::Auth.set(&token, Some(SESSION_LIFETIME)));
}

/// What a proxy that signs people in says about the one asking. Only a trusted
/// proxy is believed; anyone else could send the same headers.
pub struct RemoteUser {
    pub username: String,
    pub groups: Vec<String>,
}

pub fn is_remote_login_on() -> bool {
    env::var("REMOTE_HEADER_LOGIN").is_some_and(|value| env::is_true(&value))
}

fn is_from_trusted_proxy(request: &Request) -> bool {
    let trusted = env::split_csv(&env::var("REVERSE_PROXY_WHITELIST").unwrap_or_default());
    !request.peer.is_empty()
        && (is_loopback(&request.peer) || trusted.iter().any(|address| unmap(address) == request.peer))
}

fn remote_header(request: &Request, names: [&str; 2]) -> String {
    let value = names.into_iter().find_map(|name| request.header_bytes(name));
    value.map(|value| value.trim().to_string()).unwrap_or_default()
}

fn remote_groups(request: &Request) -> Vec<String> {
    env::split_csv(&remote_header(request, ["remote-groups", "http_remote_groups"]))
}

impl RemoteUser {
    /// The reader a proxy vouches for, when that kind of sign-in is on.
    pub fn of(request: &Request) -> Option<RemoteUser> {
        if !is_remote_login_on() {
            return None;
        }
        let username = remote_header(request, ["remote-user", "http_auth_user"]);
        if username.is_empty() {
            return None;
        }
        if !is_from_trusted_proxy(request) {
            crate::warn!("Remote header login header ignored because request source is not trusted");
            return None;
        }
        Some(RemoteUser { username, groups: remote_groups(request) })
    }
}

/// Whether one of these groups is ADMIN_GROUP.
pub fn is_admin_group(groups: &[String]) -> bool {
    let admin = env::non_empty("ADMIN_GROUP").unwrap_or_else(|| "admin".into());
    groups.contains(&admin)
}

/// Keeps an account's role and groups as the proxy last named them.
pub fn sync_groups(request: &Request, user: &mut User, groups: &[String]) -> Result<(), Halt> {
    if groups.is_empty() {
        return Ok(());
    }
    let mut unique: Vec<&String> = Vec::new();
    for group in groups {
        if !unique.contains(&group) {
            unique.push(group);
        }
    }
    let (is_admin, groups) = (is_admin_group(groups), json!(unique).to_string());
    if user.is_admin != is_admin || user.groups.as_deref().unwrap_or("[]") != groups {
        request.app.db.set_roles(user.id, is_admin, &groups)?;
        crate::debug!(format!("Updated isAdmin/groups from Remote Header for {} ({}).", user.username, user.id));
        (user.is_admin, user.groups) = (is_admin, Some(groups));
    }
    Ok(())
}

/// A signed-in reader's request.
pub struct Session<'r> {
    pub request: &'r Request,
    pub user: User,
    /// What the reader writes to Reddit with; None when they only read.
    pub credential: Option<Credential>,
    karma: Option<Lookup>,
}

/// Sends the browser to sign in, and back here afterwards.
fn sign_in_first(request: &Request, message: Option<&str>) -> Halt {
    let mut params = vec![("redirect", request.url.as_str())];
    params.extend(message.map(|message| ("message", message)));
    Reply::redirect(&format!("/login?{}", encode_form(params))).into()
}

async fn signed_in_user(request: &Request) -> Result<User, Halt> {
    let mut user = match read_session(request) {
        SignedIn::User(user) => *user,
        SignedIn::Missing => return Err(sign_in_first(request, None)),
        SignedIn::Expired => {
            request.clear_cookie(Cookie::Auth);
            return Err(sign_in_first(request, Some("session-expired")));
        }
        SignedIn::Invalid(error) => {
            crate::error!("Token verification failed:", error.to_string());
            request.clear_cookie(Cookie::Auth);
            return Err(sign_in_first(request, None));
        }
        SignedIn::MissingUser => {
            crate::debug!("User not found in database for token");
            request.clear_cookie(Cookie::Auth);
            return Err(sign_in_first(request, Some("user-not-found")));
        }
        SignedIn::DatabaseError(error) => {
            crate::error!("Database error:", error.to_string());
            return Err(Reply::redirect("/login?message=database-error").into());
        }
    };
    if is_remote_login_on() && is_from_trusted_proxy(request) {
        sync_groups(request, &mut user, &remote_groups(request))?;
    }
    let expires = user.oidc_token_expires_at.filter(|expires| *expires != 0 && user.oidc_sub.is_some());
    if expires.is_some_and(|expires| expires - now_seconds() < REFRESH_EARLY) {
        // Without new tokens the session goes on.
        if let Err(error) = request.app.oidc.refresh(&request.app.db, user.id).await {
            crate::warn!("OIDC refresh attempt failed; continuing without refresh.", error.to_string());
        }
    }
    Ok(user)
}

/// Lets signed-in readers through, and sends anyone else to sign in.
pub async fn authenticate(request: &Request) -> Result<Session<'_>, Halt> {
    let user = signed_in_user(request).await?;
    let credential = write_credential(&user);
    // The header shows the karma of the Reddit account the reader writes as.
    // The lookup runs alongside the route's own requests. Only GETs look: a
    // write sends Reddit nothing but itself, even when it shows its form again.
    let karma = credential
        .as_ref()
        .filter(|_| request.method == Method::GET)
        .map(|credential| request.app.accounts.lookup(credential));
    Ok(Session { request, user, credential, karma })
}

/// Lets only administrators through. Their pages for managing accounts write
/// nothing to Reddit.
pub async fn authenticate_admin(request: &Request) -> Result<Session<'_>, Halt> {
    let user = signed_in_user(request).await?;
    if !user.is_admin {
        return Err(Reply::text(403, "Only admins can access this route.").into());
    }
    Ok(Session { request, user, credential: None, karma: None })
}

impl Session<'_> {
    /// How the reader's requests reach Reddit.
    pub fn access(&self) -> Result<Access, Halt> {
        Ok(Access::of(&self.request.app.db, &self.user)?)
    }

    /// The reader's subscriptions, in lower case.
    pub fn subscribed(&self) -> Result<Vec<String>, Halt> {
        let names = self.request.app.db.subscriptions(self.user.id)?;
        Ok(names.iter().map(|name| name.to_lowercase()).collect())
    }

    /// What posts and comments are drawn with, for part of a page.
    pub fn fragment(&self, query: ViewQuery) -> Result<Page, Halt> {
        let saved = if self.user.enable_saving {
            self.request.app.db.saved_names(self.user.id)?.into_iter().collect()
        } else {
            Default::default()
        };
        Ok(Page {
            user: Some(self.user.clone()),
            query,
            can_write: self.credential.is_some(),
            saved,
            ..self.request.page()
        })
    }

    /// The same for a whole page, whose header lists subscriptions and karma.
    /// The karma is left out when Reddit takes too long over it.
    pub async fn page(&self, query: ViewQuery) -> Result<Page, Halt> {
        let account = match &self.karma {
            Some(lookup) => tokio::time::timeout(HEADER_ACCOUNT_WAIT, lookup.clone()).await.ok().flatten(),
            None => None,
        };
        let subscriptions = self.request.app.db.subscriptions_by_name(self.user.id)?;
        Ok(Page { account, subscriptions, ..self.fragment(query)? })
    }

    /// The name of the Reddit account the reader writes as.
    pub async fn account_name(&self) -> Option<String> {
        self.request.app.accounts.name(self.credential.as_ref()).await
    }
}
