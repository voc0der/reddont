//! The dashboard: preferences, API key, invites and, for an admin, accounts.
use super::{logged, refuse};
use crate::api_auth::{Sources, generate_key};
use crate::auth::{Session, authenticate, authenticate_admin, is_remote_login_on};
use crate::crypto::{hex, random_bytes};
use crate::db::{Account, Preferences};
use crate::js::{Json, truthy};
use crate::passwords;
use crate::reddit_auth::{
    self, app_status, credential_status, describe_plan, instance_read_only, normalize_input, normalize_primary,
    read_stored,
};
use crate::reddit_oauth::normalize_app_id;
use crate::utils::page_messages::dashboard_message;
use crate::views::{Dashboard, UserForm, ViewQuery};
use crate::web::{Halt, Outcome, Reply, Request};
use serde_json::json;

fn to_dashboard(message: &str) -> Reply {
    Reply::redirect(&format!("/dashboard?message={message}"))
}

pub async fn dashboard(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let (user, db) = (&session.user, &request.app.db);
    let is_admin = db.is_admin(user.id)?;
    // Admins see every invite. Anyone else sees the ones they created, if any
    // (an admin who has since lost the role), so they can still delete them.
    let invites = db.invites((!is_admin).then_some(user.id))?;
    let credential = credential_status(user.reddit_auth_headers.as_deref()).unwrap_or_else(|error| {
        crate::warn!(
            "Failed to read stored Reddit credential status",
            json!({ "userId": user.id, "error": error.to_string() })
        );
        reddit_auth::Status::none()
    });
    let sources = Sources::read();
    let account = session.account_name().await;
    let app = app_status(user.reddit_oauth_app_id.as_deref());
    let cleanup = request.app.cleanups.status(user.id);
    let accounts = if is_admin { db.accounts()? } else { Vec::new() };
    let view = Dashboard {
        user,
        message: dashboard_message(request.param("message")),
        instance_read_only: instance_read_only(),
        credential: &credential,
        app: &app,
        primary: normalize_primary(user.reddit_auth_primary.as_deref()),
        plan: &describe_plan(db, user)?,
        cleanup: cleanup.as_ref(),
        account: account.as_deref(),
        api_sources: &sources.describe(),
        api_sources_configured: sources.configured,
        is_admin,
        invites: Some(invites.as_slice()).filter(|invites| is_admin || !invites.is_empty()),
        accounts: &accounts,
    };
    Ok(Reply::page(view.page(&session.page(request.view_query()).await?)))
}

pub async fn regenerate_key(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let change = request.app.db.set_api_key(session.user.id, Some(&generate_key()));
    let done = logged(change, "Failed to regenerate API key").is_some();
    Ok(to_dashboard(if done { "api-key-regenerated" } else { "api-key-regenerate-failed" }))
}

pub async fn revoke_key(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let done = logged(request.app.db.set_api_key(session.user.id, None), "Failed to revoke API key").is_some();
    Ok(to_dashboard(if done { "api-key-revoked" } else { "api-key-revoke-failed" }))
}

/// What the form says about the stored Reddit credential, and whether to share
/// it. A blank field keeps what's stored, and only a cookie can be shared.
fn credential_change(session: &Session) -> Result<(Option<Option<String>>, bool), reddit_auth::Invalid> {
    let request = session.request;
    if request.is_checked("clearRedditAuth") {
        return Ok((Some(None), false));
    }
    let typed = request.field("redditAuthCredential");
    let change = if typed.trim().is_empty() {
        None
    } else {
        let credential = normalize_input(typed, request.field("redditAuthType"))?;
        Some(credential.map(|credential| reddit_auth::serialize(&credential)).transpose()?.flatten())
    };
    if !request.is_checked("shareRedditCookie") {
        return Ok((change, false));
    }
    let stored = change.as_ref().unwrap_or(&session.user.reddit_auth_headers);
    let credential = stored.as_deref().map(read_stored).transpose()?.flatten();
    let has_cookie = credential.is_some_and(|credential| credential.cookie.is_some());
    Ok((change, has_cookie))
}

pub async fn update_preferences(request: &Request) -> Outcome {
    let session = authenticate(request).await?;
    let user = &session.user;
    let (reddit_auth_headers, share_reddit_cookie) = match credential_change(&session) {
        Ok(change) => change,
        Err(error) => {
            crate::warn!(
                "Rejected invalid Reddit credential input",
                json!({ "userId": user.id, "error": error.to_string() })
            );
            return Ok(to_dashboard("reddit-credential-invalid"));
        }
    };
    let typed_app = request.field("redditOAuthAppId");
    let reddit_oauth_app_id = if request.is_checked("clearRedditOAuth") {
        Some(None)
    } else if typed_app.trim().is_empty() {
        None
    } else {
        match normalize_app_id(typed_app) {
            Ok(app_id) => Some(app_id),
            Err(error) => {
                crate::warn!(
                    "Rejected invalid Reddit app ID",
                    json!({ "userId": user.id, "error": error.to_string() })
                );
                return Ok(to_dashboard("reddit-app-id-invalid"));
            }
        }
    };
    let has_app = reddit_oauth_app_id.as_ref().unwrap_or(&user.reddit_oauth_app_id).is_some();
    let theme = Some(request.field("themePreference")).filter(|theme| !theme.is_empty()).unwrap_or("auto");
    // Older or instance-locked forms leave the field out and keep the stored
    // preference. A checked box comes after the hidden "0", as a list.
    let read_only = request.body.get("readOnly").filter(|_| !instance_read_only()).map(|value| value != "0");
    let new_app = reddit_oauth_app_id.clone().flatten();
    let preferences = Preferences {
        infinite_scroll: request.is_checked("infiniteScroll"),
        use_classic_layout: request.is_checked("useClassicLayout"),
        theme_preference: theme.into(),
        high_res_thumbnails: request.is_checked("highResThumbnails"),
        show_nsfw_thumbnails: request.is_checked("showNsfwThumbnails"),
        enable_saving: request.is_checked("enableSaving"),
        follow_reddit_collapse: request.is_checked("followRedditCollapse"),
        read_only,
        share_reddit_cookie,
        share_reddit_oauth: request.is_checked("shareRedditOAuth") && has_app,
        reddit_auth_primary: normalize_primary(Some(request.field("redditAuthPrimary"))),
        reddit_auth_headers,
        reddit_oauth_app_id,
    };
    let change = request.app.db.set_preferences(user.id, &preferences);
    if logged(change, "Error updating preferences:").is_none() {
        return Ok(to_dashboard("preferences-failed"));
    }
    // A new app is checked now, while its owner is looking: the token it gets
    // is kept for their requests.
    if let Some(app_id) = new_app
        && !request.app.reddit.check_app(&app_id).await
    {
        return Ok(to_dashboard("reddit-app-no-token"));
    }
    Ok(Reply::redirect("/dashboard"))
}

/// A POST, so it takes the CSRF token: the session cookie comes along when
/// another site links here, but a link can't make an invite.
pub async fn create_invite(request: &Request) -> Outcome {
    let session = authenticate_admin(request).await?;
    // An invite works like a password, so its token is 128 random bits.
    let added = request.app.db.add_invite(&hex(&random_bytes::<16>()), session.user.id);
    Ok(match logged(added, "Failed to create invite") {
        Some(()) => Reply::redirect("/dashboard"),
        None => Reply::text(500, "failed to create invite"),
    })
}

/// Admins can delete any invite, and its creator their own.
pub async fn delete_invite(request: &Request, id: &str) -> Outcome {
    let session = authenticate(request).await?;
    let (user, db) = (&session.user, &request.app.db);
    let failed = || Reply::text(500, "failed to delete invite");
    let Some(invite) = logged(db.invite(id), "Failed to delete invite") else { return Ok(failed()) };
    let invite = invite.ok_or_else(|| refuse(404, "Invite not found."))?;
    if !user.is_admin && invite.created_by != Some(user.id) {
        crate::warn!(format!(
            "Refused to let {} ({}) delete invite {}: not an admin or its creator",
            user.username, user.id, invite.id
        ));
        return Err(refuse(403, "Only admins and the invite's creator can delete it."));
    }
    Ok(match logged(db.delete_invite(invite.id), "Failed to delete invite") {
        Some(()) => Reply::redirect("/dashboard"),
        None => failed(),
    })
}

fn account_id(id: &str) -> Option<i64> {
    (!id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.parse().ok()).flatten()
}

fn managed_account(request: &Request, id: &str) -> Result<Account, Halt> {
    let account = account_id(id).map(|id| request.app.db.account(id)).transpose()?.flatten();
    account.ok_or_else(|| refuse(404, "User not found."))
}

async fn form(session: &Session<'_>, account: &Account, deleting: bool, message: Option<&str>) -> Outcome {
    let form = UserForm { account, deleting, message, remote_header_login: is_remote_login_on() };
    Ok(Reply::page(form.page(&session.page(ViewQuery::default()).await?)))
}

pub async fn edit_page(request: &Request, id: &str) -> Outcome {
    let session = authenticate_admin(request).await?;
    form(&session, &managed_account(request, id)?, false, None).await
}

pub async fn edit(request: &Request, id: &str) -> Outcome {
    let session = authenticate_admin(request).await?;
    let account = managed_account(request, id)?;
    let (username, role) = (request.field("username").trim(), request.field("role"));
    // A password sent as anything but text is refused, not ignored.
    let is_text = |name: &str| !truthy(request.body.at(name)) || request.body.at(name).is_string();
    let password = request.filled("password");
    let matches = is_text("password") && is_text("confirm_password") && password == request.filled("confirm_password");
    let problem = if username.is_empty() {
        Some("Username is required.")
    } else if role != "admin" && role != "user" {
        Some("Choose a valid role.")
    } else {
        (!matches).then_some("Passwords do not match.")
    };
    if let Some(problem) = problem {
        return Ok(form(&session, &account, false, Some(problem)).await?.with_status(400));
    }
    let change = async {
        let password_hash = match password {
            Some(password) => Some(passwords::hash(password).await?),
            None => None,
        };
        let db = &request.app.db;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(db.update_account(
            session.user.id,
            account.id,
            username,
            role == "admin",
            password_hash.as_deref(),
        )?)
    };
    let (status, message) = match change.await {
        Ok(Ok(())) => return Ok(Reply::redirect("/dashboard?message=user-updated#users")),
        Ok(Err(refusal)) => refusal,
        Err(error) => {
            crate::error!("Failed to update user", error.to_string());
            (500, "Failed to update user. Try again.")
        }
    };
    Ok(form(&session, &account, false, Some(message)).await?.with_status(status))
}

pub async fn delete_page(request: &Request, id: &str) -> Outcome {
    let session = authenticate_admin(request).await?;
    let account = managed_account(request, id)?;
    if account.id == session.user.id {
        return Err(refuse(409, "You cannot delete your own account."));
    }
    form(&session, &account, true, None).await
}

pub async fn delete(request: &Request, id: &str) -> Outcome {
    let session = authenticate_admin(request).await?;
    let change = request.app.db.delete_account(session.user.id, account_id(id));
    match logged(change, "Failed to delete user") {
        Some(Ok(())) => Ok(Reply::redirect("/dashboard?message=user-deleted#users")),
        Some(Err((status, message))) => Err(refuse(status, message)),
        None => Ok(Reply::redirect("/dashboard?message=user-delete-failed#users")),
    }
}
