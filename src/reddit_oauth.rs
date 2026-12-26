//! Reddit's application-only OAuth for an "installed app", as teddit's
//! use_reddit_oauth does it: the app's ID alone, with no secret and no Reddit
//! account, gets a bearer token for oauth.reddit.com. Apps are created at
//! https://old.reddit.com/prefs/apps/ ("installed app" type).
use crate::crypto::base64;
use crate::env;
use crate::js::{Json, encode_form, now_ms, number};
use crate::upstream::{Request, Upstream};
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const TOKEN_URL: &str = "https://www.reddit.com/api/v1/access_token";
const INSTALLED_CLIENT_GRANT: &str = "https://oauth.reddit.com/grants/installed_client";
/// Reddit's device ID for clients that ask not to be tracked.
const DEVICE_ID: &str = "DO_NOT_TRACK_THIS_DEVICE";
/// Reddit granted 24-hour tokens on 2026-11-05; renew a little before expiry.
const RENEW_EARLY_MS: f64 = 5.0 * 60.0 * 1000.0;
const DEFAULT_LIFETIME_MS: f64 = 60.0 * 60.0 * 1000.0;
/// After Reddit refuses an app, wait before asking again, so a revoked app
/// doesn't cost a token request on every page.
const RETRY_AFTER_MS: f64 = 60.0 * 1000.0;

#[derive(Debug, PartialEq)]
pub struct InvalidAppId;

impl std::fmt::Display for InvalidAppId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Reddit app ID is invalid")
    }
}

/// The app ID in pasted text, or None when it's blank.
pub fn normalize_app_id(input: &str) -> Result<Option<String>, InvalidAppId> {
    let mut value = input.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = value.strip_prefix(quote).and_then(|value| value.strip_suffix(quote)) {
            value = inner.trim();
            break;
        }
    }
    if value.is_empty() {
        return Ok(None);
    }
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    if !(10..=40).contains(&value.len()) || !value.bytes().all(allowed) {
        return Err(InvalidAppId);
    }
    Ok(Some(value.to_string()))
}

/// teddit's instance-wide settings, with its names: USE_REDDIT_OAUTH=true
/// turns on the app REDDIT_APP_ID names, for every signed-in user.
pub fn is_instance_app_on() -> bool {
    env::trimmed("USE_REDDIT_OAUTH").is_some_and(|value| env::is_true(&value))
}

/// The instance's app ID, or None when USE_REDDIT_OAUTH is off or
/// REDDIT_APP_ID isn't an app ID.
pub fn instance_app_id() -> Option<String> {
    if !is_instance_app_on() {
        return None;
    }
    normalize_app_id(&env::var("REDDIT_APP_ID")?).ok().flatten()
}

type Pending = Shared<BoxFuture<'static, Option<String>>>;

enum Entry {
    Granted { token: String, expires_at: f64 },
    Refused { retry_at: f64 },
    Asking(Pending),
}

/// Tokens by app ID.
#[derive(Default)]
pub struct Tokens(Mutex<HashMap<String, Entry>>);

impl Tokens {
    /// A bearer token for the app, or None when Reddit won't grant one. Callers
    /// asking at the same time share one token request.
    pub async fn get(self: &Arc<Self>, upstream: &Upstream, app_id: &str, user_agent: &'static str) -> Option<String> {
        let pending = {
            let mut tokens = self.0.lock().unwrap();
            let now = now_ms();
            match tokens.get(app_id) {
                Some(Entry::Asking(pending)) => pending.clone(),
                Some(Entry::Granted { token, expires_at }) if now < *expires_at => return Some(token.clone()),
                Some(Entry::Refused { retry_at }) if now < *retry_at => return None,
                _ => {
                    let pending = self.ask(upstream.clone(), app_id.to_string(), user_agent);
                    tokens.insert(app_id.to_string(), Entry::Asking(pending.clone()));
                    pending
                }
            }
        };
        pending.await
    }

    /// Asks in a task of its own, so the request finishes even if the page
    /// that started it is gone.
    fn ask(self: &Arc<Self>, upstream: Upstream, app_id: String, user_agent: &'static str) -> Pending {
        let tokens = self.clone();
        let asking = tokio::spawn(async move {
            let granted = request_token(&upstream, &app_id, user_agent).await;
            let token = granted.as_ref().map(|(token, _)| token.clone());
            let entry = match granted {
                Some((token, expires_at)) => Entry::Granted { token, expires_at },
                None => Entry::Refused { retry_at: now_ms() + RETRY_AFTER_MS },
            };
            tokens.0.lock().unwrap().insert(app_id, entry);
            token
        });
        asking.map(|token| token.ok().flatten()).boxed().shared()
    }

    /// Drops a token Reddit stopped accepting, so the next request asks for a
    /// new one. Tokens this module didn't grant are ignored.
    pub fn forget(&self, stale: &str) {
        self.0.lock().unwrap().retain(|_, entry| !matches!(entry, Entry::Granted { token, .. } if token == stale));
    }
}

async fn request_token(upstream: &Upstream, app_id: &str, user_agent: &str) -> Option<(String, f64)> {
    let request =
        Request::post(TOKEN_URL, encode_form([("grant_type", INSTALLED_CLIENT_GRANT), ("device_id", DEVICE_ID)]))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Authorization", format!("Basic {}", base64(format!("{app_id}:").as_bytes())))
            .header("User-Agent", user_agent);
    let response = match upstream.send(request).await {
        Ok(response) => response,
        Err(error) => {
            crate::warn!("Reddit OAuth token request failed", json!({ "error": error.to_string() }));
            return None;
        }
    };
    let status = response.status();
    let body = response.json().await.unwrap_or(Value::Null);
    let usable = |token: &&str| !token.contains(|c: char| c.is_whitespace() || c.is_ascii_control());
    let Some(token) = body.text("access_token").filter(usable).filter(|_| (200..300).contains(&status)) else {
        let mut details = json!({ "status": status });
        if let Some(error) = body.at("error").as_str() {
            details["error"] = json!(error);
        }
        crate::warn!("Reddit refused an OAuth token request", details);
        return None;
    };
    let seconds = number(body.at("expires_in"));
    let lifetime = if seconds.is_finite() && seconds > 0.0 { seconds * 1000.0 } else { DEFAULT_LIFETIME_MS };
    Some((token.to_string(), now_ms() + (lifetime - RENEW_EARLY_MS).max(lifetime / 2.0)))
}
