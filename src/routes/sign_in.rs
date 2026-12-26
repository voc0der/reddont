//! Signing in with a password or by a proxy's word, and registering.
use super::{logged, refuse, requested_redirect};
use crate::auth::{self, RemoteUser, SignedIn, read_session, sync_groups};
use crate::cookies::Cookie;
use crate::db::{Invite, NewUser, User};
use crate::js::{encode_component, now_ms};
use crate::passwords;
use crate::utils::page_messages::login_message;
use crate::views::SignIn;
use crate::web::{Halt, Outcome, Reply, Request};
use serde_json::json;

fn is_bypassed(request: &Request) -> bool {
    request.param("bypass_oidc").is_some_and(crate::env::is_true)
}

pub async fn page(request: &Request) -> Outcome {
    let redirect = requested_redirect(request);
    let asked = login_message(request.param("message"));
    let sso = request.app.oidc.is_enabled();
    let message = match read_session(request) {
        SignedIn::User(_) => return Ok(Reply::redirect("/")),
        SignedIn::Missing => asked,
        SignedIn::Expired => {
            request.clear_cookie(Cookie::Auth);
            asked.or(login_message(Some("session-expired")))
        }
        SignedIn::Invalid(error) => {
            crate::warn!("Ignoring invalid auth token on /login", error.to_string());
            request.clear_cookie(Cookie::Auth);
            asked
        }
        SignedIn::MissingUser => {
            request.clear_cookie(Cookie::Auth);
            asked.or(login_message(Some("user-not-found")))
        }
        SignedIn::DatabaseError(error) => {
            crate::error!("Failed to validate auth token on /login:", error.to_string());
            let message = asked.or(login_message(Some("database-error")));
            let form = SignIn { message, sso, redirect: Some(&redirect) };
            return Ok(Reply::page(form.page(&request.page())));
        }
    };
    if sso && !is_bypassed(request) {
        return Ok(Reply::redirect(&format!("/auth/oidc/login?redirect={}", encode_component(&redirect))));
    }
    if let Some(remote) = RemoteUser::of(request) {
        return remote_sign_in(request, &remote, &redirect).await;
    }
    let form = SignIn { message, sso, redirect: Some(&redirect) };
    Ok(Reply::page(form.page(&request.page())))
}

/// Signs in the reader a trusted proxy names, with a new account the first
/// time.
async fn remote_sign_in(request: &Request, remote: &RemoteUser, redirect: &str) -> Outcome {
    let db = &request.app.db;
    let id = match db.user_named(&remote.username)? {
        Some(mut user) => {
            sync_groups(request, &mut user, &remote.groups)?;
            user.id
        }
        None => {
            let password_hash = passwords::hash(&passwords::random()).await?;
            let added = db.add_user(&NewUser {
                username: &remote.username,
                password_hash: &password_hash,
                is_admin: auth::is_admin_group(&remote.groups),
                groups: &json!(remote.groups).to_string(),
                ..NewUser::default()
            });
            match logged(added, "Error creating user from headers:") {
                Some(id) => id,
                None => return Ok(failed(request, "Error creating account, please try again.")),
            }
        }
    };
    auth::sign_in(request, &remote.username, id);
    Ok(Reply::redirect(redirect))
}

/// The sign-in form again, with why it's back.
fn failed(request: &Request, message: &str) -> Reply {
    Reply::page(SignIn { message: Some(message), ..SignIn::default() }.page(&request.page()))
}

pub async fn submit(request: &Request) -> Outcome {
    let (username, password) = (request.field("username"), request.field("password"));
    if username.is_empty() || password.is_empty() {
        return Ok(failed(request, "Both username and password are required."));
    }
    // The client's own address counts only behind a trusted proxy (see
    // REVERSE_PROXY_WHITELIST); otherwise it's the direct peer's.
    let address = request.client_address();
    let limits = &request.app.login_limits;
    // Logged as typed, up to a point: a failed sign-in's name is the sender's.
    let shown_name = json!(username.chars().take(100).collect::<String>());
    if limits.is_blocked(&address, username, now_ms()) {
        crate::warn!(format!("Refused sign-in for user {shown_name} from {address}: too many failed sign-ins"));
        return Ok(failed(request, "Too many failed sign-ins. Try again in 15 minutes.").with_status(429));
    }
    let user = request.app.db.user_named(username)?;
    if let Some(User { id, password_hash: Some(hash), .. }) = &user
        && passwords::verify(password, hash).await?
    {
        limits.clear(&address, username);
        auth::sign_in(request, username, *id);
        return Ok(Reply::redirect(&requested_redirect(request)));
    }
    limits.record_failure(&address, username, now_ms());
    crate::warn!(format!("Failed sign-in for user {shown_name} from {address}"));
    Ok(failed(request, "Invalid credentials, try again."))
}

pub fn sign_out(request: &Request) -> Reply {
    request.clear_cookie(Cookie::Auth);
    Reply::redirect("/login")
}

/// Who may register: the first user, or someone with an unused invite.
enum Admission {
    FirstUser,
    Invited(Invite),
}

fn admission(request: &Request) -> Result<Admission, Halt> {
    let db = &request.app.db;
    if !db.has_users()? {
        return Ok(Admission::FirstUser);
    }
    let refused = match request.param("token").map(|token| db.invite_with_token(token)).transpose()? {
        None => "this instance requires an invite",
        Some(None) => "this invite token is invalid",
        Some(Some(invite)) if invite.used_at.is_some() => "this invite has been claimed",
        Some(Some(invite)) => return Ok(Admission::Invited(invite)),
    };
    Err(Reply::page(request.page().register_page(Some(refused), None, true)).into())
}

pub fn register_page(request: &Request) -> Outcome {
    admission(request)?;
    Ok(Reply::page(request.page().register_page(None, request.param("token"), false)))
}

pub async fn register(request: &Request) -> Outcome {
    let admission = admission(request)?;
    let (username, password) = (request.field("username"), request.field("password"));
    let confirmation = request.field("confirm_password");
    if [username, password, confirmation].contains(&"") {
        return Err(refuse(400, "All fields are required"));
    }
    let again =
        |message: &str| Ok(Reply::page(request.page().register_page(Some(message), request.param("token"), false)));
    let db = &request.app.db;
    if db.user_named(username)?.is_some() {
        return again(&format!("user by the name \"{username}\" exists, choose a different username"));
    }
    if password != confirmation {
        return again("passwords do not match, try again");
    }
    let password_hash = passwords::hash(password).await?;
    let is_admin = matches!(admission, Admission::FirstUser);
    let user = NewUser { username, password_hash: &password_hash, is_admin, groups: "[]", ..NewUser::default() };
    let added = match &admission {
        Admission::FirstUser => db.add_user(&user).map(Some),
        Admission::Invited(invite) => db.add_invited_user(invite.id, &user),
    };
    match logged(added, "Error registering user") {
        Some(Some(id)) => {
            auth::sign_in(request, username, id);
            Ok(Reply::redirect("/"))
        }
        Some(None) => again("this invite has been claimed"),
        None => again("error registering user, try again later"),
    }
}

/// The page the service worker keeps for when there's no connection. It's the
/// same for everyone, so it has the header of a reader with no name.
pub fn offline(request: &Request) -> Outcome {
    let user = User { theme_preference: Some("auto".into()), ..User::default() };
    let page = crate::views::Page { user: Some(user), ..request.page() };
    Ok(Reply::page(page.offline_page()))
}
