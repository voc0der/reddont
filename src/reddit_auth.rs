//! How a user's requests reach Reddit: their own cookie, bearer token or OAuth
//! app, the instance's app, or what other users share.
use crate::db::{Db, User};
use crate::env;
use crate::js::{Json, length, show};
use crate::reddit_oauth::{instance_app_id, normalize_app_id};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

const MAX_INPUT_LENGTH: usize = 20000;
/// The columns of a browser's cookie table, which a pasted one may include.
const IGNORED_COOKIE_EXPORT_KEYS: [&str; 14] = [
    "domain",
    "expires",
    "hostonly",
    "httponly",
    "name",
    "path",
    "priority",
    "samesite",
    "secure",
    "session",
    "size",
    "source_port",
    "source_scheme",
    "value",
];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

static AUTHORIZATION: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)Authorization\s*:\s*(.+)$"));
static BEARER: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)Bearer\s+(.+)$"));
static COOKIE_HEADER: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)Cookie\s*:\s*(.+)$"));
static COOKIE_HEADER_LINES: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?is)Cookie\s*:\s*(.+)$"));
static COOKIE_PREFIX: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?i)Cookie\s*:"));
static COOKIE_COLON: LazyLock<Regex> = LazyLock::new(|| regex(r"^([A-Za-z0-9._-]+)\s*:\s*(.+)$"));
static LINE_FOLD: LazyLock<Regex> = LazyLock::new(|| regex(r"[\r\n]+[ \t]*"));

/// Why pasted text isn't a usable credential. Never includes the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Invalid(pub &'static str);

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// Headers that sign a request in to Reddit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Credential {
    pub authorization: Option<String>,
    pub cookie: Option<String>,
}

impl Credential {
    fn is_empty(&self) -> bool {
        self.authorization.is_none() && self.cookie.is_none()
    }

    pub fn to_json(&self) -> Value {
        let mut headers = json!({});
        if let Some(authorization) = &self.authorization {
            headers["authorization"] = json!(authorization);
        }
        if let Some(cookie) = &self.cookie {
            headers["cookie"] = json!(cookie);
        }
        headers
    }
}

fn header_safe(value: &str) -> Result<(), Invalid> {
    if value.chars().any(|c| c != '\t' && c.is_ascii_control()) {
        return Err(Invalid("Reddit credential contains invalid header characters"));
    }
    Ok(())
}

fn clean_header_value(value: &str) -> Result<&str, Invalid> {
    let mut cleaned = value.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = cleaned.strip_prefix(quote).and_then(|value| value.strip_suffix(quote)) {
            cleaned = inner.trim();
            break;
        }
    }
    header_safe(cleaned)?;
    Ok(cleaned)
}

fn captured<'a>(pattern: &Regex, text: &'a str) -> Option<&'a str> {
    pattern.captures(text).and_then(|found| found.get(1)).map(|found| found.as_str().trim())
}

fn normalize_authorization(value: &str, allow_bare: bool) -> Result<Option<String>, Invalid> {
    let cleaned = clean_header_value(value)?;
    let value = captured(&AUTHORIZATION, cleaned).unwrap_or(cleaned);
    let token = captured(&BEARER, value).unwrap_or(if allow_bare { value } else { "" });
    if token.is_empty() {
        return Ok(None);
    }
    if token.contains(char::is_whitespace) {
        return Err(Invalid("Bearer token must not contain whitespace"));
    }
    Ok(Some(format!("Bearer {token}")))
}

/// Cookies in the order their names first came, each with its last value.
#[derive(Default)]
struct CookiePairs(Vec<(String, String)>);

fn cookie_pair(name: &str, value: &str) -> Result<Option<(String, String)>, Invalid> {
    let name = name.trim();
    let named = !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !IGNORED_COOKIE_EXPORT_KEYS.contains(&name.to_ascii_lowercase().as_str());
    if !named {
        return Ok(None);
    }
    let value = clean_header_value(value)?;
    if value.is_empty() || value.contains(';') {
        return Ok(None);
    }
    Ok(Some((name.to_string(), value.to_string())))
}

impl CookiePairs {
    fn add(&mut self, pair: Option<(String, String)>) {
        let Some((name, value)) = pair else { return };
        match self.0.iter_mut().find(|(known, _)| *known == name) {
            Some((_, known)) => *known = value,
            None => self.0.push((name, value)),
        }
    }

    fn add_header(&mut self, value: &str) -> Result<(), Invalid> {
        let value = value.trim();
        for part in captured(&COOKIE_HEADER, value).unwrap_or(value).split(';') {
            if let Some((name, value)) = part.trim().split_once('=') {
                self.add(cookie_pair(name, value)?);
            }
        }
        Ok(())
    }

    fn add_line(&mut self, line: &str) -> Result<(), Invalid> {
        let line = line.trim();
        if line.contains('=') {
            return self.add_header(line);
        }
        if let Some(pair) = COOKIE_COLON.captures(line) {
            self.add(cookie_pair(&pair[1], &pair[2])?);
        }
        Ok(())
    }

    fn header(&self) -> Option<String> {
        if self.0.is_empty() {
            return None;
        }
        Some(self.0.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join("; "))
    }
}

/// Whether text is one Cookie header wrapped over several lines.
fn is_wrapped_cookie_header(raw: &str) -> bool {
    raw.contains(['\r', '\n']) && (COOKIE_PREFIX.is_match(raw) || raw.contains(';'))
}

fn normalize_cookie(input: &str) -> Result<Credential, Invalid> {
    let raw = input.trim();
    let mut pairs = CookiePairs::default();
    if is_wrapped_cookie_header(raw) {
        pairs.add_header(&LINE_FOLD.replace_all(captured(&COOKIE_HEADER_LINES, raw).unwrap_or(raw), ""))?;
    } else {
        for line in raw.lines() {
            pairs.add_line(line)?;
        }
    }
    match pairs.header() {
        Some(cookie) => Ok(Credential { authorization: None, cookie: Some(cookie) }),
        None => Err(Invalid("Reddit cookie input must include cookie name/value pairs")),
    }
}

/// Reads what a user pastes on the dashboard: a Cookie or Authorization
/// header, cookie name/value pairs, or a bare value of the type they name.
pub fn normalize_input(input: &str, kind: &str) -> Result<Option<Credential>, Invalid> {
    let raw = input.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    if length(raw) > MAX_INPUT_LENGTH {
        return Err(Invalid("Reddit credential is too long"));
    }
    match kind {
        "bearer" => {
            // Only quotes, say, would otherwise save as no credential at all.
            let authorization = normalize_authorization(raw, true)?.ok_or(Invalid("Bearer token is empty"))?;
            return Ok(Some(Credential { authorization: Some(authorization), cookie: None }));
        }
        "cookie" => return normalize_cookie(raw).map(Some),
        "reddit_session" => {
            if raw.contains('=') || COOKIE_PREFIX.is_match(raw) {
                return normalize_cookie(raw).map(Some);
            }
            let (name, value) =
                cookie_pair("reddit_session", raw)?.ok_or(Invalid("Reddit session cookie value is invalid"))?;
            return Ok(Some(Credential { authorization: None, cookie: Some(format!("{name}={value}")) }));
        }
        _ => {}
    }
    if is_wrapped_cookie_header(raw) {
        return normalize_cookie(raw).map(Some);
    }

    // None before an Authorization line, Some(None) after one with a scheme
    // other than Bearer.
    let mut authorization = None;
    let mut pairs = CookiePairs::default();
    for line in raw.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(value) = captured(&AUTHORIZATION, line) {
            authorization = Some(normalize_authorization(value, false)?);
        } else if let Some(bearer) = normalize_authorization(line, false)? {
            authorization = Some(Some(bearer));
        } else {
            pairs.add_line(line)?;
        }
    }
    // An Authorization header with another scheme, such as Basic, is refused
    // rather than saved as no token.
    if authorization == Some(None) {
        return Err(Invalid("Only a Bearer authorization header is supported"));
    }
    let credential = Credential { authorization: authorization.flatten(), cookie: pairs.header() };
    if credential.is_empty() {
        return Err(Invalid("Paste a Bearer authorization header, Cookie header, or cookie name/value pairs"));
    }
    Ok(Some(credential))
}

/// Reads a stored credential: JSON, or text an older version saved as pasted.
pub fn read_stored(value: &str) -> Result<Option<Credential>, Invalid> {
    if value.is_empty() {
        return Ok(None);
    }
    match serde_json::from_str::<Value>(value) {
        Ok(headers) => read_headers(&headers),
        Err(_) => normalize_input(value, "auto"),
    }
}

pub fn read_headers(headers: &Value) -> Result<Option<Credential>, Invalid> {
    let mut credential = Credential::default();
    if headers.is("authorization") {
        credential.authorization = normalize_authorization(&show(headers.at("authorization")), false)?;
    }
    if headers.is("cookie") {
        credential.cookie = normalize_cookie(&show(headers.at("cookie")))?.cookie;
    }
    Ok(Some(credential).filter(|credential| !credential.is_empty()))
}

/// The credential as the database keeps it.
pub fn serialize(credential: &Credential) -> Result<Option<String>, Invalid> {
    Ok(read_headers(&credential.to_json())?.map(|credential| credential.to_json().to_string()))
}

fn user_credential(user: &User) -> Option<Credential> {
    read_stored(user.reddit_auth_headers.as_deref()?).unwrap_or_else(|_| {
        crate::warn!("Ignoring invalid stored Reddit credential", json!({ "userId": user.id }));
        None
    })
}

fn user_app_id(user: &User) -> Option<String> {
    normalize_app_id(user.reddit_oauth_app_id.as_deref()?).unwrap_or_else(|_| {
        crate::warn!("Ignoring invalid stored Reddit app ID", json!({ "userId": user.id }));
        None
    })
}

pub fn instance_read_only() -> bool {
    env::var("REDDONT_READ_ONLY").is_some_and(|value| env::is_true(&value))
}

/// The credential that signs in as the user's own Reddit account. Never
/// consult the read fallback plan or mint an app-only token. Keep cookies and
/// bearer tokens on their own hosts.
pub fn own_credential(user: &User) -> Option<Credential> {
    let credential = user_credential(user)?;
    let signed_in = |cookie: &String| cookie.starts_with("reddit_session=") || cookie.contains("; reddit_session=");
    if let Some(cookie) = credential.cookie.filter(signed_in) {
        return Some(Credential { authorization: None, cookie: Some(cookie) });
    }
    Some(Credential { authorization: Some(credential.authorization?), cookie: None })
}

/// Writes have exactly one identity: the user's own.
pub fn write_credential(user: &User) -> Option<Credential> {
    if user.read_only || instance_read_only() {
        return None;
    }
    own_credential(user)
}

pub fn normalize_primary(value: Option<&str>) -> &'static str {
    if value == Some("oauth") { "oauth" } else { "cookie" }
}

/// One way of reaching Reddit: a saved credential, or an OAuth app's token.
#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    Headers(Credential),
    App(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Own,
    Shared,
    Instance,
}

#[derive(Clone, Debug, PartialEq)]
struct Method {
    source: Source,
    way: Way,
}

impl Method {
    fn is_app(&self) -> bool {
        matches!(self.way, Way::App(_))
    }
}

/// A user's saved ways of reaching Reddit, the one they chose to try first
/// leading. `shared` keeps what they share: the cookie, never a bearer token,
/// and the app.
fn user_methods(user: &User, shared: bool) -> Vec<Method> {
    let source = if shared { Source::Shared } else { Source::Own };
    let credential = if shared {
        Some(user)
            .filter(|user| user.share_reddit_cookie)
            .and_then(user_credential)
            .and_then(|credential| credential.cookie)
            .map(|cookie| Credential { authorization: None, cookie: Some(cookie) })
    } else {
        user_credential(user)
    };
    let app = Some(user).filter(|user| !shared || user.share_reddit_oauth).and_then(user_app_id);
    let mut methods: Vec<Method> = [credential.map(Way::Headers), app.map(Way::App)]
        .into_iter()
        .flatten()
        .map(|way| Method { source, way })
        .collect();
    if normalize_primary(user.reddit_auth_primary.as_deref()) == "oauth" {
        methods.reverse();
    }
    methods
}

/// What other users share, in a stable order so requests stay on the same
/// accounts: the first sharer's ways in their order, then a way they don't
/// share from the next sharer who does.
fn shared_methods(db: &Db) -> crate::db::Result<Vec<Method>> {
    let mut methods: Vec<Method> = Vec::new();
    for sharer in db.reddit_sharers()? {
        for method in user_methods(&sharer, true) {
            if !methods.iter().any(|known| known.is_app() == method.is_app()) {
                methods.push(method);
            }
        }
        if methods.len() == 2 {
            break;
        }
    }
    Ok(methods)
}

/// The ways a signed-in user's requests reach Reddit, first one first. Their
/// own cookie and app lead, in their order, then the instance's app
/// (USE_REDDIT_OAUTH). Users with neither start with the instance's app, then
/// what other users share. An app already in the list isn't tried twice.
fn plan(db: &Db, user: &User) -> crate::db::Result<Vec<Method>> {
    let instance = instance_app_id().map(|app| Method { source: Source::Instance, way: Way::App(app) });
    let mut methods: Vec<Method> = Vec::new();
    if user.reddit_auth_headers.is_some() || user.reddit_oauth_app_id.is_some() {
        methods.extend(user_methods(user, false));
        methods.extend(instance);
    } else {
        methods.extend(instance);
        methods.extend(shared_methods(db)?);
    }
    let mut kept: Vec<Method> = Vec::new();
    for method in methods {
        if !method.is_app() || !kept.iter().any(|known| known.way == method.way) {
            kept.push(method);
        }
    }
    Ok(kept)
}

/// The ways a request may reach Reddit, each the fallback of the one before.
/// Without any, requests go signed out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Access(pub Vec<Way>);

impl Access {
    /// The ways this user's requests go.
    pub fn of(db: &Db, user: &User) -> crate::db::Result<Access> {
        Ok(Access(plan(db, user)?.into_iter().map(|method| method.way).collect()))
    }

    /// Whether requests authenticate with Reddit at all.
    pub fn is_authenticated(&self) -> bool {
        !self.0.is_empty()
    }
}

/// The plan in words, for the user's dashboard; values stay hidden.
pub fn describe_plan(db: &Db, user: &User) -> crate::db::Result<String> {
    let plan = plan(db, user)?;
    if plan.is_empty() {
        return Ok("no Reddit authentication".into());
    }
    let labels: Vec<&str> = plan
        .iter()
        .map(|method| match (method.source, method.is_app()) {
            (Source::Own, false) => "your saved credential",
            (Source::Own, true) => "your OAuth app",
            (Source::Shared, false) => "a cookie another user shares",
            (Source::Shared, true) => "an OAuth app another user shares",
            (Source::Instance, _) => "this instance's OAuth app",
        })
        .collect();
    Ok(labels.join(", then "))
}

/// Whether something is saved, and a description that hides its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub configured: bool,
    pub description: String,
}

impl Status {
    pub fn none() -> Self {
        Status { configured: false, description: "not configured".into() }
    }
}

pub fn credential_status(stored: Option<&str>) -> Result<Status, Invalid> {
    let Some(credential) = read_stored(stored.unwrap_or(""))? else { return Ok(Status::none()) };
    let mut parts = Vec::new();
    if credential.authorization.is_some() {
        parts.push("bearer token".to_string());
    }
    if let Some(cookie) = &credential.cookie {
        let names: Vec<&str> = cookie
            .split(';')
            .filter_map(|pair| pair.trim().split('=').next())
            .filter(|name| !name.is_empty())
            .collect();
        parts.push(format!("cookies ({})", names.join(", ")));
    }
    Ok(Status { configured: true, description: parts.join(" and ") })
}

/// The saved app ID is shown only by its end, like cookies by their names.
pub fn app_status(stored: Option<&str>) -> Status {
    match normalize_app_id(stored.unwrap_or("")) {
        Ok(Some(app)) => {
            Status { configured: true, description: format!("app ID ending in {}", &app[app.len() - 4..]) }
        }
        _ => Status::none(),
    }
}
