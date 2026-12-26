//! Single sign-on with OpenID Connect.
use super::logged;
use crate::auth;
use crate::cookies::Cookie;
use crate::db::NewUser;
use crate::env;
use crate::js::Json;
use crate::oidc::{groups_from_claims, is_admin_from_claims, is_allowed_by_groups, username_from_claims};
use crate::passwords;
use crate::utils::safe_redirect::{FALLBACK, safe_redirect_target};
use crate::web::{Halt, Outcome, Reply, Request};
use serde_json::json;
use std::time::Duration;

/// How long the reader has to sign in at the provider.
const SIGN_IN_TIME: Duration = Duration::from_secs(10 * 60);
const COOKIES: [Cookie; 4] = [Cookie::OidcState, Cookie::OidcNonce, Cookie::OidcVerifier, Cookie::OidcRedirect];

/// Back to the sign-in page, which says why. `bypass_oidc` keeps it from
/// sending the reader straight to the provider again.
fn back_to_login(message: &str) -> Reply {
    Reply::redirect(&format!("/login?bypass_oidc=true&message={message}"))
}

/// A setting that's on unless it's set to something other than true.
fn is_on_by_default(name: &str) -> bool {
    env::var(name).is_none_or(|value| env::is_true(&value))
}

pub fn start(request: &Request) -> Outcome {
    if !request.app.oidc.is_enabled() {
        crate::warn!("[OIDC] OIDC not enabled, redirecting to login with bypass");
        return Ok(back_to_login("oidc-not-configured"));
    }
    let redirect = safe_redirect_target(request.param("redirect"), FALLBACK);
    match request.app.oidc.start() {
        Ok(sign_in) => {
            for (cookie, value) in
                COOKIES.into_iter().zip([&sign_in.state, &sign_in.nonce, &sign_in.code_verifier, &redirect])
            {
                request.set_cookie(cookie.set(value, Some(SIGN_IN_TIME)));
            }
            Ok(Reply::redirect(&sign_in.authorization_url))
        }
        Err(error) => {
            crate::error!("[OIDC] Failed to start OIDC login:", error.to_string());
            Ok(back_to_login("oidc-start-failed"))
        }
    }
}

pub async fn callback(request: &Request) -> Outcome {
    if !request.app.oidc.is_enabled() {
        return Ok(back_to_login("oidc-not-configured"));
    }
    // The sign-in in flight ends here, however it goes.
    COOKIES.into_iter().for_each(|cookie| request.clear_cookie(cookie));
    match finish(request).await {
        Err(Halt::Failed(error)) => {
            crate::error!("OIDC callback failed", error);
            Ok(back_to_login("oidc-failed"))
        }
        outcome => outcome,
    }
}

async fn finish(request: &Request) -> Outcome {
    let [state, nonce, verifier, redirect] = COOKIES.map(|cookie| request.cookies.get(cookie));
    let (Some(state), Some(nonce), Some(verifier)) = (state, nonce, verifier) else {
        crate::warn!(
            "OIDC callback missing cookies",
            json!({ "state": state.is_some(), "nonce": nonce.is_some(), "code_verifier": verifier.is_some() })
        );
        return Ok(back_to_login("oidc-session-expired"));
    };
    let redirect = safe_redirect_target(redirect, FALLBACK);
    let (db, oidc) = (&request.app.db, &request.app.oidc);
    let (tokens, claims) = oidc.finish(&request.query, state, nonce, verifier).await?;
    let sub = claims.text("sub").unwrap_or_default();
    crate::info!(format!("[OIDC] Callback successful for sub: {sub}"));

    let groups = groups_from_claims(&claims);
    if !is_allowed_by_groups(&groups) {
        return Ok(back_to_login("oidc-group-missing"));
    }
    let is_first_admin = !db.has_users()? && is_on_by_default("OIDC_FIRST_USER_ADMIN");
    let is_admin = is_first_admin || is_admin_from_claims(&claims, &groups);
    let groups = json!(groups).to_string();
    let refresh_token = tokens.refresh_token.as_deref().map(|token| oidc.encrypt(token));
    let refresh_token = refresh_token.as_deref();

    if let Some(user) = db.user_with_oidc_sub(sub)? {
        db.update_oidc(user.id, refresh_token, tokens.expires_at, is_admin, &groups)?;
        auth::sign_in(request, &user.username, user.id);
        return Ok(Reply::redirect(&redirect));
    }

    let username = username_from_claims(&claims).unwrap_or_else(|| sub.to_string()).trim().to_string();
    if let Some(user) = db.user_named(&username)? {
        // An account linked to another OIDC identity stays its own: a new
        // identity with the same username (someone given a former user's name
        // at the provider, say) can't take it over.
        if user.oidc_sub.is_some() {
            crate::warn!(format!(
                "[OIDC] Refused sub {sub}: the username '{username}' belongs to an account linked to another OIDC identity"
            ));
            return Ok(back_to_login("oidc-name-taken"));
        }
        crate::info!(format!("Linking existing user '{username}' to OIDC sub: {sub}"));
        db.link_oidc(user.id, sub, refresh_token, tokens.expires_at, is_admin, &groups)?;
        auth::sign_in(request, &user.username, user.id);
        return Ok(Reply::redirect(&redirect));
    }

    if !is_on_by_default("OIDC_AUTO_REGISTER") {
        return Ok(back_to_login("oidc-not-registered"));
    }
    let password_hash = passwords::hash(&passwords::random()).await?;
    let added = db.add_user(&NewUser {
        username: &username,
        password_hash: &password_hash,
        is_admin,
        groups: &groups,
        oidc_sub: Some(sub),
        oidc_refresh_token: refresh_token,
        oidc_token_expires_at: tokens.expires_at,
    });
    let Some(id) = logged(added, "OIDC callback failed") else { return Ok(back_to_login("oidc-failed")) };
    crate::info!(format!("Created new OIDC user '{username}' with sub: {sub}"));
    auth::sign_in(request, &username, id);
    Ok(Reply::redirect(&redirect))
}
