//! The steps every request goes through before, and after, its route.
use super::files::is_fresh;
use super::request::parse_form;
use super::{Halt, Outcome, Reply, Request};
use crate::app::App;
use crate::cookies::Cookie;
use crate::crypto::{base64, hex, random_bytes, same_secret, sha256};
use crate::js::{now_ms, parse_json};
use crate::limits::{Budget, WINDOW_MS};
use crate::media_proxy::PREFIX as MEDIA_PREFIX;
use crate::{auth, routes};
use axum::body::{Body, to_bytes};
use axum::http::{self, HeaderMap, HeaderName, HeaderValue, Method, Response, StatusCode, header};
use serde_json::{Value, json};
use std::sync::Arc;

pub const RATE_LIMIT_MESSAGE: &str = "Too many requests from this IP, please try again later.";

/// Reddit's bytes, which go on as they came. The compression layer looks for
/// this.
#[derive(Clone, Copy)]
pub struct PassedThrough;

/// Answers a request.
pub async fn answer(app: Arc<App>, request: http::Request<Body>, peer: String) -> Response<Body> {
    let (parts, body) = request.into_parts();
    let mut request = Request::new(app, parts.method, &parts.uri, parts.headers, peer);
    let mut response = match read_body(&request, body).await {
        Ok(body) => {
            request.body = body;
            route(&mut request).await
        }
        Err(reply) => reply.into(),
    };
    let headers = response.headers_mut();
    for cookie in request.take_cookies().iter().flat_map(|cookie| HeaderValue::from_str(cookie)) {
        headers.append(header::SET_COOKIE, cookie);
    }
    // Other sites may not frame reddont, which holds Reddit credentials and
    // one-click settings; links leave without the page's address; and a browser
    // reads each file only as the type sent. ZAP's baseline scan checks these
    // (dev/zap/).
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    response
}

/// The largest body a route takes. "Load more comments" posts every hidden
/// reply's ID back: a group of about 6,000 of Reddit's 13-character IDs passes
/// the usual 100 KB, so that route accepts about 130,000. Form encoding can use
/// nine bytes per character in a 40,000-character text post.
fn body_limit(path: &str) -> usize {
    const KB: usize = 1024;
    let parts: Vec<String> = path.split('/').skip(1).map(str::to_lowercase).collect();
    match parts.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["comments", _, "more", ..] => 2048 * KB,
        ["reddit", "submit" | "edit", ..] => 384 * KB,
        _ => 100 * KB,
    }
}

/// Reads a form's fields or a JSON body; other bodies are left alone.
async fn read_body(request: &Request, body: Body) -> Result<Value, Reply> {
    let kind = request.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_lowercase();
    let is_json = kind == "application/json";
    if !is_json && kind != "application/x-www-form-urlencoded" {
        return Ok(Value::Null);
    }
    if request.header("content-encoding").is_some_and(|encoding| encoding != "identity") {
        return Err(Reply::error(415, "Unsupported Media Type"));
    }
    let body = to_bytes(body, body_limit(request.path())).await.map_err(|error| {
        // axum wraps the limit's error in its own.
        let is_too_large =
            std::error::Error::source(&error).is_some_and(|cause| cause.is::<http_body_util::LengthLimitError>());
        if is_too_large { Reply::error(413, "Payload Too Large") } else { Reply::error(400, "Bad Request") }
    })?;
    if !is_json {
        return Ok(parse_form(&body));
    }
    if body.is_empty() {
        return Ok(Value::Null);
    }
    parse_json(&body).filter(|body| body.is_object() || body.is_array()).ok_or_else(|| Reply::error(400, "Bad Request"))
}

/// Whether `path` is `prefix` or below it.
fn is_below(path: &str, prefix: &str) -> bool {
    let start = path.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix));
    start && matches!(path.as_bytes().get(prefix.len()), None | Some(b'/'))
}

async fn route(request: &mut Request) -> Response<Body> {
    let app = request.app.clone();
    if let Some(file) = app.resources.serve(request).await {
        return file;
    }
    // The key-authenticated API goes ahead of the cookie, CSRF and browser rate
    // limit steps: it keeps no state, uses no cookies, and enforces its own
    // source addresses and rate limit.
    if is_below(request.path(), routes::api::PREFIX) {
        let reply = routes::api::answer(request).await;
        return finish(request, reply);
    }
    // Reddit's media goes ahead of the CSRF cookie, so a cached file carries no
    // Set-Cookie, and ahead of the browser rate limit, which one page of
    // thumbnails would use up.
    if let Some(media) = app.media.as_ref().filter(|_| is_below(request.path(), MEDIA_PREFIX)) {
        return match auth::authenticate(request).await {
            Ok(_) => {
                let path = &request.url[MEDIA_PREFIX.len()..];
                let mut response = media.serve(&request.method, path, &request.headers).await;
                response.extensions_mut().insert(PassedThrough);
                response
            }
            Err(halt) => finish(request, Err(halt)),
        };
    }
    let outcome = match browser_checks(request) {
        Err(reply) => Err(reply.into()),
        Ok(budget) => {
            let outcome = routes::answer(request).await;
            outcome
                .map(|reply| with_budget(reply, &budget))
                .map_err(|halt| halt.map(|reply| with_budget(reply, &budget)))
        }
    };
    finish(request, outcome)
}

/// The CSRF check and rate limit of browser pages.
fn browser_checks(request: &mut Request) -> Result<Budget, Reply> {
    // A cookie too short to be one of ours doesn't count.
    let cookie = request.cookies.get(Cookie::Csrf).filter(|token| token.len() >= 32).map(String::from);
    request.csrf = cookie.clone().unwrap_or_else(|| {
        let token = hex(&random_bytes::<32>());
        request.set_cookie(Cookie::Csrf.set(&token, None));
        token
    });
    if !matches!(request.method, Method::GET | Method::HEAD | Method::OPTIONS) {
        let header = request.header("x-csrf-token").filter(|token| !token.is_empty());
        let token = header.unwrap_or_else(|| request.field("_csrf"));
        if !cookie.is_some_and(|cookie| same_secret(&cookie, token)) {
            crate::warn!(
                "Rejected request due to invalid CSRF token",
                json!({ "method": request.method.as_str(), "path": request.path() })
            );
            return Err(Reply::text(403, "Invalid CSRF token"));
        }
    }
    let budget = request.app.page_limit.count(&request.client_address(), now_ms());
    if budget.exceeded {
        return Err(over_budget(Reply::text(429, RATE_LIMIT_MESSAGE), &budget));
    }
    Ok(budget)
}

/// Says how much of its budget the client has left.
pub fn with_budget(mut reply: Reply, budget: &Budget) -> Reply {
    let window = (WINDOW_MS / 1000.0) as u64;
    for (name, value) in [
        ("ratelimit-policy", format!("{};w={window}", budget.limit)),
        ("ratelimit-limit", budget.limit.to_string()),
        ("ratelimit-remaining", budget.remaining.to_string()),
        ("ratelimit-reset", budget.reset_seconds.to_string()),
    ] {
        reply = reply.with_header(HeaderName::from_static(name), &value);
    }
    reply
}

pub fn over_budget(reply: Reply, budget: &Budget) -> Reply {
    with_budget(reply, budget).with_header(header::RETRY_AFTER, &budget.reset_seconds.to_string())
}

/// Turns a route's outcome into the response, with a tag a browser can ask by
/// next time.
fn finish(request: &Request, outcome: Outcome) -> Response<Body> {
    let mut reply = match outcome {
        Ok(reply) => reply,
        Err(Halt::Reply(reply)) => *reply,
        Err(Halt::Failed(error)) => {
            crate::error!(format!("{} {} failed", request.method, request.path()), error);
            Reply::error(500, "Internal Server Error")
        }
    };
    let is_read = matches!(request.method, Method::GET | Method::HEAD);
    if reply.status == StatusCode::OK && is_read {
        let etag = format!("W/\"{:x}-{}\"", reply.body.len(), base64(&sha256(&reply.body)[..20]).trim_end_matches('='));
        reply = reply.with_header(header::ETAG, &etag);
        if is_fresh(&request.headers, Some(&etag), None) {
            reply.status = StatusCode::NOT_MODIFIED;
            reply.headers.remove(header::CONTENT_TYPE);
            reply.body.clear();
            return reply.into();
        }
    }
    if reply.status != StatusCode::NO_CONTENT {
        reply = reply.clone().with_header(header::CONTENT_LENGTH, &reply.body.len().to_string());
    }
    if request.method == Method::HEAD {
        reply.body.clear();
    }
    reply.into()
}

/// Whether a response is worth compressing: text of some size.
pub fn is_compressible(headers: &HeaderMap, extensions: &http::Extensions) -> bool {
    let text = |name| headers.get(name).and_then(|value: &HeaderValue| value.to_str().ok());
    let kind = text(header::CONTENT_TYPE).unwrap_or("").split(';').next().unwrap_or("");
    let is_text = kind.starts_with("text/")
        || kind.ends_with("+xml")
        || kind.ends_with("+json")
        || matches!(kind, "application/json" | "application/javascript" | "image/vnd.microsoft.icon");
    let is_large =
        text(header::CONTENT_LENGTH).and_then(|length| length.parse::<u64>().ok()).is_none_or(|length| length >= 1024);
    is_text && is_large && extensions.get::<PassedThrough>().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_posts_and_threads_get_larger_bodies() {
        assert_eq!(body_limit("/comments/abc/more"), 2 << 20);
        assert_eq!(body_limit("/reddit/submit"), 384 << 10);
        assert_eq!(body_limit("/Reddit/Edit/abc"), 384 << 10);
        assert_eq!(body_limit("/subscribe"), 100 << 10);
    }

    #[test]
    fn a_prefix_ends_at_a_slash() {
        assert!(is_below("/proxy/i.redd.it/a.jpg", "/proxy"));
        assert!(is_below("/API/v1", "/api/v1"));
        assert!(!is_below("/proxyx", "/proxy"));
        assert!(!is_below("/", "/proxy"));
    }
}
