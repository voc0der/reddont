//! Requests to Reddit.
//!
//! www.reddit.com started answering signed-in cookies with its network-security
//! block page one endpoint at a time: /api/morechildren (2026-10-23), /r/all
//! listings (2026-10-29) and search (2026-10-31). old.reddit.com serves every
//! request reddont makes to the same cookie, with the same JSON (checked
//! 2026-10-31), so all cookie requests go there. Anonymous requests to
//! old.reddit.com redirect to its login page, so only cookie requests go there.
//!
//! On 2026-11-03 both hosts started blocking every sorted listing
//! (/r/x/hot.json, /hot.json) and search.json for cookie sessions, whatever the
//! client. Their HTML pages and /api/info.json still answer the cookie, so
//! cookie feeds and searches read the page for its order and next-page cursor,
//! then load those things from /api/info.json.
//!
//! On 2026-11-04 old.reddit.com started blocking /api/morechildren.json for
//! cookie sessions. /api/morechildren.api, Reddit's other JSON extension,
//! returns the same JSON and isn't blocked, so cookie load more uses it.
//!
//! On 2026-11-05 it blocked /api/info.json the same way. /api/info.api returns
//! the same listing, so cookie feeds and searches load their things from it.
use crate::js::Json;
use crate::params::Params;
use crate::reddit_auth::{Access, Credential, Way};
use crate::reddit_oauth::Tokens;
use crate::upstream::{Request, Response, Upstream};
use crate::utils::reddit_comments::{MORE_COMMENTS_LIMIT, comment_sort};
use crate::utils::reddit_listing::Listing;
use crate::utils::reddit_page::{ListingPage, read_listing_page};
use crate::utils::{is_community_name, is_fullname, is_word, sanitize_subreddit_path};
use futures_util::future::try_join_all;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

const WWW_HOST: &str = "https://www.reddit.com";
const COOKIE_HOST: &str = "https://old.reddit.com";
/// Bearer tokens, including those an OAuth app gets, go to oauth.reddit.com,
/// which serves the same JSON without the .json extension; www.reddit.com
/// refuses them. On 2026-11-05 it answered every request reddont makes to an
/// app's token.
const OAUTH_HOST: &str = "https://oauth.reddit.com";
/// /api/info takes up to 100 fullnames.
const INFO_BATCH_SIZE: usize = 100;
/// old.reddit.com redirects a multi to its canonical spelling: each name in
/// its community's case, missing communities dropped (seen 2026-11-03).
const MAX_PAGE_REDIRECTS: usize = 2;
const CANONICAL_PAGES_KEPT: usize = 100;
const WRITE_TIMEOUT: Duration = Duration::from_secs(15);
const ACCOUNT_PAGE_TIMEOUT: Duration = Duration::from_secs(30);
/// Of 100 subscriptions each.
const MAX_SUBSCRIPTION_PAGES: usize = 40;

/// Sent on every request to Reddit, the media proxy's included.
pub const BROWSER_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36";

/// Things by fullname.
type Things = HashMap<String, Value>;

/// A Reddit account's name.
fn is_account_name(name: &str) -> bool {
    (1..=20).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_short_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A post or comment ID from an address, or None.
pub fn sanitize_thing_id(id: &str) -> Option<&str> {
    Some(id.trim()).filter(|id| is_word(id))
}

/// "/r/a+b/hot/" and "/r/A+B/hot" are the same kind of page: "/hot".
fn page_kind(url: &Url) -> &str {
    let path = url.path();
    let rest = match path.strip_prefix("/r/") {
        Some(rest) if !rest.is_empty() && !rest.starts_with('/') => &rest[rest.find('/').unwrap_or(rest.len())..],
        _ => path,
    };
    rest.strip_suffix('/').unwrap_or(rest)
}

fn reddit_url(host: &str, pathname: &str, params: &Params) -> Option<Url> {
    let mut url = Url::parse(host).ok()?.join(pathname).ok()?;
    let query = params.encode();
    url.set_query(Some(query.as_str()).filter(|query| !query.is_empty()));
    Some(url)
}

/// A JSON endpoint's path: oauth.reddit.com serves JSON without an extension,
/// www and old reddit need .json.
fn json_path(pathname: &str, host: &str) -> String {
    if host == OAUTH_HOST { pathname.to_string() } else { format!("{pathname}.json") }
}

fn is_safe_header_value(value: &str) -> bool {
    !value.chars().any(|c| c.is_ascii_control())
}

/// How one attempt makes its requests.
#[derive(Clone, Debug, Default)]
struct Fetch {
    credential: Credential,
    manual_redirects: bool,
    deadline: Option<Instant>,
}

impl Fetch {
    fn new(credential: &Credential) -> Self {
        let safe = |value: &Option<String>| value.clone().filter(|value| is_safe_header_value(value));
        Fetch {
            credential: Credential { authorization: safe(&credential.authorization), cookie: safe(&credential.cookie) },
            ..Fetch::default()
        }
    }

    /// Uses a write credential: no redirects, and a time limit.
    fn writing(credential: &Credential, timeout: Duration) -> Option<Self> {
        let mut fetch = Fetch::new(credential);
        fetch.manual_redirects = true;
        fetch.deadline = Some(Instant::now() + timeout);
        (fetch.uses_cookie() || fetch.credential.authorization.is_some()).then_some(fetch)
    }

    fn uses_cookie(&self) -> bool {
        self.credential.cookie.is_some()
    }

    fn host(&self) -> &'static str {
        if self.uses_cookie() {
            COOKIE_HOST
        } else if self.credential.authorization.is_some() {
            OAUTH_HOST
        } else {
            WWW_HOST
        }
    }

    fn prepare(&self, request: Request) -> Request {
        let mut request = request
            .header("User-Agent", BROWSER_USER_AGENT)
            .header("Accept", "application/json")
            .deadline(self.deadline);
        if let Some(authorization) = &self.credential.authorization {
            request = request.header("Authorization", authorization);
        }
        if let Some(cookie) = &self.credential.cookie {
            request = request.header("Cookie", cookie);
        }
        if self.manual_redirects { request.manual_redirects() } else { request }
    }
}

/// A Reddit account: its name and karma. A karma Reddit leaves out is None.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub name: String,
    pub post_karma: Option<i64>,
    pub comment_karma: Option<i64>,
}

/// What a write made: its ID, and the thing itself when Reddit sent it back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    pub id: String,
    pub thing: Option<Value>,
}

/// Why a write failed, in words for the reader, with a status for the page.
#[derive(Clone, Debug, PartialEq)]
pub struct WriteError {
    pub message: String,
    pub status: u16,
}

impl WriteError {
    fn new(message: &str, status: u16) -> Self {
        WriteError { message: message.into(), status }
    }
    fn unconfirmed() -> Self {
        Self::new("Reddit did not confirm the action. Check Reddit before trying again.", 502)
    }
}

/// A post or comment thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub submission: Value,
    pub comments: Vec<Value>,
}

/// Makes a request each way `$access` names, in turn, while it fails.
/// `$complete` says whether a result is worth keeping without asking the
/// fallback; when none is, the first result Reddit sent wins.
macro_rules! with_fallback {
    ($self:expr, $access:expr, |$fetch:ident| $attempt:expr) => {
        with_fallback!($self, $access, |$fetch| $attempt, |_| true)
    };
    ($self:expr, $access:expr, |$fetch:ident| $attempt:expr, $complete:expr) => {{
        let mut answer = None;
        for way in ways($access) {
            let Some(fetch) = $self.authorize(way).await else { continue };
            let $fetch = &fetch;
            let result = $attempt;
            if result.as_ref().is_some_and($complete) {
                answer = result;
                break;
            }
            if answer.is_none() {
                answer = result;
            }
        }
        answer
    }};
}

/// Signed out is the one way without any other.
fn ways(access: &Access) -> Vec<Option<&Way>> {
    if access.0.is_empty() { vec![None] } else { access.0.iter().map(Some).collect() }
}

fn listing(json: &Value) -> Option<Listing> {
    let data = json.get("data")?;
    Some(Listing {
        after: data.at("after").as_str().map(String::from),
        items: data.get("children")?.as_array()?.clone(),
        expires_at: None,
    })
}

fn thread(json: &Value) -> Option<Thread> {
    let mut first = listing(json.get(0)?)?;
    if first.items.is_empty() {
        return None;
    }
    Some(Thread { submission: first.items.swap_remove(0), comments: listing(json.get(1)?)?.items })
}

fn kind(thing: &Value) -> &str {
    thing.at("kind").as_str().unwrap_or("")
}

fn name(thing: &Value) -> Option<&str> {
    thing.at("data").at("name").as_str()
}

/// The texts, each once, in the order they first come.
fn unique(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    names.into_iter().filter(|name| seen.insert(name.clone())).collect()
}

#[derive(Clone)]
pub struct Geddit(Arc<State>);

struct State {
    upstream: Upstream,
    tokens: Arc<Tokens>,
    /// Requested page path -> the canonical path old reddit redirected it to,
    /// so a feed's later loads skip the redirect. Oldest first.
    canonical_pages: Mutex<Vec<(String, String)>>,
}

impl Geddit {
    pub fn new(upstream: Upstream) -> Self {
        Geddit(Arc::new(State { upstream, tokens: Arc::default(), canonical_pages: Mutex::default() }))
    }

    #[cfg(feature = "test-hooks")]
    pub fn canonical_pages(&self) -> Vec<(String, String)> {
        self.0.canonical_pages.lock().unwrap().clone()
    }

    /// Whether Reddit grants the app a token, which is kept for later requests.
    pub async fn check_app(&self, app_id: &str) -> bool {
        self.app_token(app_id).await.is_some()
    }

    async fn app_token(&self, app_id: &str) -> Option<String> {
        self.0.tokens.get(&self.0.upstream, app_id, BROWSER_USER_AGENT).await
    }

    /// None when the OAuth app can't get a token.
    async fn authorize(&self, way: Option<&Way>) -> Option<Fetch> {
        match way {
            None => Some(Fetch::default()),
            Some(Way::Headers(credential)) => Some(Fetch::new(credential)),
            Some(Way::App(app_id)) => {
                let token = self.app_token(app_id).await?;
                Some(Fetch::new(&Credential { authorization: Some(format!("Bearer {token}")), cookie: None }))
            }
        }
    }

    /// Every request to Reddit. An OAuth token Reddit stops accepting is
    /// dropped, so the next request gets a new one.
    async fn request(&self, request: Request, fetch: &Fetch) -> Option<Response> {
        let response = self.0.upstream.send(fetch.prepare(request)).await.ok()?;
        if response.status() == 401 && fetch.host() == OAUTH_HOST {
            let authorization = fetch.credential.authorization.as_deref().unwrap_or("");
            self.0.tokens.forget(authorization.strip_prefix("Bearer ").unwrap_or(authorization));
        }
        Some(response)
    }

    /// A JSON answer; a body that isn't JSON is None, and the log keeps the
    /// status.
    async fn read_path(&self, pathname: &str, params: &Params, fetch: &Fetch, request: &str) -> Option<Value> {
        self.read_json(reddit_url(fetch.host(), &json_path(pathname, fetch.host()), params)?, fetch, request).await
    }

    async fn read_json(&self, url: Url, fetch: &Fetch, request: &str) -> Option<Value> {
        let response = self.request(Request::get(url.as_str()), fetch).await?;
        if !response.ok() {
            crate::warn!(
                format!("Reddit refused a {request} request"),
                json!({ "host": url.host_str(), "status": response.status() })
            );
        }
        response.json().await.ok()
    }

    /// Does something on Reddit. It is sent once: even a timeout or a bad
    /// response can follow a successful submission, so neither redirects nor
    /// the read retry path apply.
    pub async fn write(&self, action: &str, fields: &Params, credential: &Credential) -> Result<Written, WriteError> {
        let Some(fetch) = Fetch::writing(credential, WRITE_TIMEOUT) else {
            return Err(WriteError::new("Save your own Reddit credential in Preferences.", 403));
        };
        let host = fetch.host();
        let fields = fields.clone().with("api_type", "json").with("raw_json", "1");
        let mut request = Request::post(format!("{host}/api/{action}"), fields.encode());
        if fetch.uses_cookie() {
            let me = self.request(Request::get(format!("{host}/api/me.json")), &fetch).await;
            let me = me.ok_or_else(WriteError::unconfirmed)?;
            let mut modhash = None;
            if me.ok() {
                let me = me.json().await.map_err(|_| WriteError::unconfirmed())?;
                modhash = me.at("data").text("modhash").map(String::from);
            }
            let Some(modhash) = modhash.filter(|modhash| is_safe_header_value(modhash)) else {
                let message = "Reddit did not accept your session cookie. Update it in Preferences.";
                return Err(WriteError::new(message, 403));
            };
            request = request.header("X-Modhash", modhash);
        }
        let response = self.request(request, &fetch).await.ok_or_else(WriteError::unconfirmed)?;
        match response.status() {
            401 | 403 => {
                let message = "Reddit denied this action. Check your credential and permissions.";
                return Err(WriteError::new(message, 403));
            }
            429 => return Err(WriteError::new("Reddit is rate limiting this account. Try again later.", 429)),
            _ if !response.ok() => return Err(WriteError::unconfirmed()),
            _ => {}
        }
        // A vote or a delete answers with nothing to read.
        let bare = matches!(action, "vote" | "del");
        if bare && response.status() == 204 {
            return Ok(Written::default());
        }
        let result = response.json().await.map_err(|_| WriteError::unconfirmed())?;
        read_write_answer(action, bare, &result)
    }

    /// A comment just written, read the way listings read things, with the
    /// credential that wrote it. None when Reddit doesn't list it (yet).
    pub async fn written_comment(&self, id: &str, credential: &Credential) -> Option<Value> {
        self.written_thing(&format!("t1_{id}"), credential).await
    }

    /// A post or comment by fullname, read with a write credential: one just
    /// written, or one about to be edited. None when Reddit doesn't list it.
    pub async fn written_thing(&self, name: &str, credential: &Credential) -> Option<Value> {
        let fetch = Fetch::writing(credential, WRITE_TIMEOUT)?;
        self.things(&[name.to_string()], &fetch, "written thing").await?.remove(name)
    }

    /// Up to `limit` of an account's own posts (kind "t3") or comments ("t1"),
    /// newest first, read with its write credential; Reddit lists at most the
    /// newest 1,000. None when Reddit refuses a page.
    pub async fn account_things(
        &self,
        account: &str,
        kind: &str,
        credential: &Credential,
        limit: usize,
    ) -> Option<Vec<Value>> {
        let mut things: Vec<Value> = Vec::new();
        let mut names = HashSet::new();
        let mut after: Option<String> = None;
        loop {
            let fetch = Fetch::writing(credential, ACCOUNT_PAGE_TIMEOUT)?;
            let mut params = Params::from([("limit", "100")]);
            if let Some(after) = &after {
                params = params.with("after", after).with("count", things.len().to_string());
            }
            let page = self.read_account_page(account, kind, &fetch, params).await?;
            let known = things.len();
            things.extend(page.items.into_iter().filter(|item| names.insert(name(item).unwrap_or("").to_string())));
            after = page.after.filter(|_| things.len() > known);
            if after.is_none() || things.len() >= limit {
                break;
            }
        }
        things.truncate(limit);
        Some(things)
    }

    /// One page of an account's posts or comments to show, newest first, after
    /// the `after` cursor that `count` things precede, read with its write
    /// credential. Posts carry their community as sr_detail and comments their
    /// post as `link`, as saved things do. None when Reddit refuses the page.
    pub async fn account_page(
        &self,
        account: &str,
        kind: &str,
        credential: &Credential,
        after: Option<&str>,
        count: i64,
        limit: usize,
    ) -> Option<Listing> {
        let mut params = Params::new().with("limit", limit.to_string());
        if let Some(after) = after.filter(|after| is_fullname(after, &["t1", "t3"])) {
            params = params.with("after", after).with("count", count.to_string());
        }
        if kind == "t3" {
            params.set("sr_detail", "true");
        }
        let fetch = Fetch::writing(credential, ACCOUNT_PAGE_TIMEOUT)?;
        let mut page = self.read_account_page(account, kind, &fetch, params).await?;
        let fetch = Fetch::writing(credential, ACCOUNT_PAGE_TIMEOUT)?;
        self.add_context(&mut page.items, &mut Things::new(), &fetch, "account listing").await;
        Some(page)
    }

    /// A page of /user/<account>/submitted (kind "t3") or /comments ("t1"),
    /// the items of that kind only. Cookies read old reddit's page and then
    /// /api/info.api, as cookie feeds do. None when Reddit refuses it.
    async fn read_account_page(&self, account: &str, wanted: &str, fetch: &Fetch, params: Params) -> Option<Listing> {
        if !is_account_name(account) || !matches!(wanted, "t1" | "t3") {
            return None;
        }
        let pathname = format!("/user/{account}/{}", if wanted == "t3" { "submitted" } else { "comments" });
        let mut page = if fetch.uses_cookie() {
            self.page_listing(&format!("{pathname}/"), params, fetch, "account listing", &[wanted]).await?
        } else {
            listing(&self.read_path(&pathname, &params, fetch, "account listing").await?)?
        };
        page.items.retain(|item| kind(item) == wanted && name(item).is_some());
        page.after = page.after.filter(|after| !page.items.is_empty() && is_fullname(after, &["t1", "t3"]));
        Some(page)
    }

    /// The communities a Reddit account subscribes to, read with its own
    /// credential: all of them or None, as what's missing may get removed here.
    /// Old reddit serves cookies this listing's JSON (checked 2026-12-31); a
    /// bearer token needs the mysubreddits scope.
    pub async fn account_subscriptions(&self, credential: &Credential) -> Option<Vec<String>> {
        let mut names = Vec::new();
        let mut params = Params::from([("limit", "100")]);
        for _ in 0..MAX_SUBSCRIPTION_PAGES {
            let fetch = Fetch::writing(credential, ACCOUNT_PAGE_TIMEOUT)?;
            let page = self.json_listing("/subreddits/mine/subscriber", &params, &fetch, "subscriptions").await?;
            let communities = page.items.iter().map(|item| item.at("data"));
            let subscribed = communities.filter(|community| community.at("user_is_subscriber") == true);
            names.extend(subscribed.filter_map(|community| community.text("display_name")).map(String::from));
            let Some(after) = page.after.filter(|after| !after.is_empty()) else { return Some(unique(names)) };
            params.set("after", after);
        }
        None
    }

    /// The Reddit account a write credential signs in as, or None. A cookie
    /// asks old reddit's /api/me.json, as writes do for their modhash; a bearer
    /// token asks oauth.reddit.com's /api/v1/me (the identity scope).
    pub async fn account(&self, credential: &Credential) -> Option<Account> {
        let fetch = Fetch::writing(credential, WRITE_TIMEOUT)?;
        let pathname = if fetch.uses_cookie() { "/api/me.json" } else { "/api/v1/me" };
        let response = self.request(Request::get(format!("{}{pathname}", fetch.host())), &fetch).await?;
        if !response.ok() {
            return None;
        }
        let body = response.json().await.ok()?;
        let me = if fetch.uses_cookie() { body.at("data") } else { &body };
        let name = me.at("name").as_str().filter(|name| is_account_name(name))?;
        Some(Account {
            name: name.to_string(),
            post_karma: me.at("link_karma").as_i64(),
            comment_karma: me.at("comment_karma").as_i64(),
        })
    }

    /// Things by fullname, as listing JSON. None when Reddit refuses a batch.
    /// Cookies read /api/info.api, which old reddit still serves them; tokens
    /// and signed-out requests read /api/info.
    async fn things(&self, names: &[String], fetch: &Fetch, request: &str) -> Option<Things> {
        let pathname = if fetch.uses_cookie() { "/api/info.api".into() } else { json_path("/api/info", fetch.host()) };
        let batches = names.chunks(INFO_BATCH_SIZE).map(async |batch| {
            let url = reddit_url(fetch.host(), &pathname, &Params::new().with("id", batch.join(","))).ok_or(())?;
            listing(&self.read_json(url, fetch, request).await.ok_or(())?).ok_or(())
        });
        let listings = try_join_all(batches).await.ok()?;
        let named = |thing: Value| Some((name(&thing)?.to_string(), thing));
        Some(listings.into_iter().flat_map(|listing| listing.items).filter_map(named).collect())
    }

    /// A cookie listing or search: old reddit's page gives the order and next
    /// page, /api/info.api the things. `kinds` are the thing types to keep.
    /// sr_detail adds each post's community, as it does for a listing.
    async fn page_listing(
        &self,
        pathname: &str,
        params: Params,
        fetch: &Fetch,
        request: &str,
        kinds: &[&str],
    ) -> Option<Listing> {
        let with_communities = params.get("sr_detail").is_some();
        let url = reddit_url(COOKIE_HOST, pathname, &params.without("sr_detail"))?;
        let host = url.host_str();
        let (response, refused) = self.fetch_listing_page(&url, fetch).await?;
        let status = response.status();
        if !response.ok() {
            let mut details = json!({ "host": host, "status": status });
            if let Some(location) = refused {
                details["location"] = json!(format!("{}{}", location.origin().ascii_serialization(), location.path()));
            }
            crate::warn!(format!("Reddit refused a {request} request"), details);
            return None;
        }
        let Some(page) = read_listing_page(&response.text().await.ok()?) else {
            crate::warn!(
                format!("Reddit sent a {request} page without a listing"),
                json!({ "host": host, "status": status })
            );
            return None;
        };
        let ListingPage { names, communities, after } = page;
        let names: Vec<String> = names.into_iter().filter(|name| kinds.contains(&&name[..2])).collect();
        if names.is_empty() {
            return Some(Listing { after, ..Listing::default() });
        }
        let mut wanted = names.clone();
        if with_communities {
            wanted.extend(names.iter().filter_map(|name| communities.get(name)).cloned());
        }
        let mut things = self.things(&unique(wanted), fetch, request).await?;
        let mut items: Vec<Value> = names.iter().filter_map(|name| things.remove(name)).collect();
        if with_communities {
            self.add_communities(&mut items, &mut things, fetch, request).await;
        }
        Some(Listing { after, items, expires_at: None })
    }

    /// Follows old reddit's redirects to the same kind of page on its own host,
    /// such as a multi's canonical spelling. A missing community redirects to
    /// community search, and a signed-out cookie to the login page: those come
    /// back unfollowed, with the refused location.
    async fn fetch_listing_page(&self, url: &Url, fetch: &Fetch) -> Option<(Response, Option<Url>)> {
        let requested = url.path();
        let mut target = url.clone();
        if let Some(canonical) = self.canonical_page(requested) {
            target.set_path(&canonical);
        }
        let fetch = Fetch { manual_redirects: true, ..fetch.clone() };
        let mut hop = 0;
        loop {
            let request = fetch.prepare(Request::get(target.as_str())).header("Accept", "text/html");
            let response = self.0.upstream.send(request).await.ok()?;
            let location = response.header("location").filter(|_| response.is_redirect()).map(String::from);
            let Some(location) = location else {
                if response.ok() && target.path() != requested {
                    self.remember_canonical_page(requested, target.path());
                }
                return Some((response, None));
            };
            let next = target.join(&location).ok()?;
            let same_host = next.origin().ascii_serialization() == COOKIE_HOST;
            if hop >= MAX_PAGE_REDIRECTS || !same_host || page_kind(&next) != page_kind(url) {
                return Some((response, Some(next)));
            }
            target = next;
            hop += 1;
        }
    }

    fn canonical_page(&self, requested: &str) -> Option<String> {
        let pages = self.0.canonical_pages.lock().unwrap();
        pages.iter().find(|(page, _)| page == requested).map(|(_, canonical)| canonical.clone())
    }

    fn remember_canonical_page(&self, requested: &str, canonical: &str) {
        let mut pages = self.0.canonical_pages.lock().unwrap();
        pages.retain(|(page, _)| page != requested);
        pages.push((requested.to_string(), canonical.to_string()));
        if pages.len() > CANONICAL_PAGES_KEPT {
            pages.remove(0);
        }
    }

    /// Search pages don't name a post's community, so those load separately;
    /// without them, posts just lack sr_detail.
    async fn add_communities(&self, items: &mut [Value], things: &mut Things, fetch: &Fetch, request: &str) {
        let missing = unique(
            items
                .iter()
                .filter(|item| kind(item) == "t3")
                .filter_map(|post| post.at("data").text("subreddit_id"))
                .filter(|name| is_fullname(name, &["t5"]) && !things.contains_key(*name))
                .map(String::from),
        );
        if !missing.is_empty() {
            things.extend(self.things(&missing, fetch, request).await.unwrap_or_default());
        }
        for post in items.iter_mut().filter(|item| kind(item) == "t3") {
            let community = post.at("data").text("subreddit_id").and_then(|name| things.get(name));
            if let Some(community) = community.filter(|community| kind(community) == "t5") {
                post["data"]["sr_detail"] = community.at("data").clone();
            }
        }
    }

    pub async fn submissions(&self, sort: &str, subreddit: &str, options: &Params, access: &Access) -> Option<Listing> {
        let known = ["best", "hot", "new", "top", "rising", "controversial"];
        let sort = if known.contains(&sort) { sort } else { "hot" };
        let subreddit = sanitize_subreddit_path(subreddit);
        let community = if subreddit.is_empty() { String::new() } else { format!("/r/{subreddit}") };
        let params = Params::from([("limit", "20"), ("include_over_18", "true")]).merge(options);
        with_fallback!(self, access, |fetch| {
            if fetch.uses_cookie() {
                self.page_listing(&format!("{community}/{sort}/"), params.clone(), fetch, "feed", &["t3"]).await
            } else {
                self.json_listing(&format!("{community}/{sort}"), &params, fetch, "feed").await
            }
        })
    }

    async fn json_listing(&self, pathname: &str, params: &Params, fetch: &Fetch, request: &str) -> Option<Listing> {
        listing(&self.read_path(pathname, params, fetch, request).await?)
    }

    /// Saved posts and comments by fullname, in the order given, with their
    /// context. Things Reddit doesn't return (a private community's, say) are
    /// left out; None when Reddit refuses.
    pub async fn saved_things(&self, names: &[String], access: &Access) -> Option<Vec<Value>> {
        let wanted = unique(names.iter().filter(|name| is_fullname(name, &["t1", "t3"])).cloned());
        if wanted.is_empty() {
            return Some(Vec::new());
        }
        with_fallback!(self, access, |fetch| {
            match self.things(&wanted, fetch, "saved").await {
                None => None,
                Some(mut things) => {
                    let saved = |thing: &Value| matches!(kind(thing), "t1" | "t3");
                    let mut items: Vec<Value> = wanted
                        .iter()
                        .filter_map(|name| things.get(name))
                        .filter(|thing| saved(thing))
                        .cloned()
                        .collect();
                    self.add_context(&mut items, &mut things, fetch, "saved").await;
                    Some(items)
                }
            }
        })
    }

    /// Gives posts without one their community as sr_detail, and comments their
    /// post as `link`: /api/info, which cookie listings load from too, sends a
    /// comment without its post's title (checked 2026-11-09). Both load in one
    /// more request; `things` holds those already loaded. What fails to load is
    /// left out.
    async fn add_context(&self, items: &mut [Value], things: &mut Things, fetch: &Fetch, request: &str) {
        let needs_community = |item: &Value| kind(item) == "t3" && !item.at("data").is("sr_detail");
        let links = items
            .iter()
            .filter(|item| kind(item) == "t1")
            .filter_map(|comment| comment.at("data").text("link_id"))
            .filter(|name| is_fullname(name, &["t3"]));
        let communities = items
            .iter()
            .filter(|item| needs_community(item))
            .filter_map(|post| post.at("data").text("subreddit_id"))
            .filter(|name| is_fullname(name, &["t5"]));
        let missing = unique(links.chain(communities).filter(|name| !things.contains_key(*name)).map(String::from));
        if !missing.is_empty() {
            things.extend(self.things(&missing, fetch, request).await.unwrap_or_default());
        }
        for comment in items.iter_mut().filter(|item| kind(item) == "t1") {
            let post = comment.at("data").text("link_id").and_then(|name| things.get(name));
            if let Some(post) = post.filter(|post| kind(post) == "t3") {
                comment["data"]["link"] = post.at("data").clone();
            }
        }
        for post in items.iter_mut().filter(|item| needs_community(item)) {
            self.add_communities(std::slice::from_mut(post), things, fetch, request).await;
        }
    }

    pub async fn subreddit(&self, subreddit: &str, access: &Access) -> Option<Value> {
        let subreddit = sanitize_subreddit_path(subreddit);
        // Multi-reddits such as home have no about page: Reddit answers 404.
        if !is_community_name(&subreddit) {
            return None;
        }
        with_fallback!(self, access, |fetch| {
            let host = fetch.host();
            let url = format!("{host}/r/{subreddit}/{}", json_path("about", host));
            // Refusals aren't logged: a community that doesn't exist 404s.
            match self.request(Request::get(url), fetch).await {
                Some(response) => {
                    let about = response.json().await.unwrap_or(Value::Null);
                    about.get("data").filter(|data| !data.is_null()).cloned()
                }
                None => None,
            }
        })
    }

    pub async fn search_submissions(&self, query: &str, options: &Params, access: &Access) -> Option<Listing> {
        let params = options.clone().with("q", query).with("type", "link");
        with_fallback!(self, access, |fetch| {
            if fetch.uses_cookie() {
                self.page_listing("/search", params.clone(), fetch, "search", &["t3"]).await
            } else {
                self.json_listing("/search", &params, fetch, "search").await
            }
        })
    }

    pub async fn search_subreddits(&self, query: &str, options: &Params, access: &Access) -> Option<Listing> {
        let params =
            Params::from([("limit", "25"), ("include_over_18", "false")]).merge(&options.clone().with("q", query));
        // For a while on 2026-11-05 Reddit answered every cookie community
        // search with an empty listing, so an empty result asks the fallback.
        with_fallback!(
            self,
            access,
            |fetch| self.json_listing("/subreddits/search", &params, fetch, "search").await,
            |results: &Listing| !results.items.is_empty()
        )
    }

    /// Searches everything, or one community when `subreddit` names it.
    pub async fn search_all(&self, query: &str, subreddit: &str, options: &Params, access: &Access) -> Option<Listing> {
        let community = sanitize_subreddit_path(subreddit);
        // An unusable community must not widen the search to all of Reddit.
        if !subreddit.is_empty() && community.is_empty() {
            return None;
        }
        let pathname = if community.is_empty() { "/search".into() } else { format!("/r/{community}/search") };
        let params = Params::from([("limit", "25"), ("include_over_18", "true"), ("type", "sr,link,user")])
            .merge(&options.clone().with("q", query));
        with_fallback!(self, access, |fetch| {
            if fetch.uses_cookie() {
                // The page lists matching communities before posts; it has no users.
                let communities = params.get("type").unwrap_or("").split(',').any(|kind| kind == "sr");
                let kinds: &[&str] = if communities { &["t5", "t3"] } else { &["t3"] };
                self.page_listing(&pathname, params.clone(), fetch, "search", kinds).await
            } else {
                self.read_path(&pathname, &params, fetch, "search").await.as_ref().and_then(search_results)
            }
        })
    }

    async fn thread(&self, pathname: &str, options: &Params, access: &Access) -> Option<Thread> {
        with_fallback!(self, access, |fetch| {
            self.read_path(pathname, options, fetch, "comments").await.as_ref().and_then(thread)
        })
    }

    pub async fn submission_comments(&self, id: &str, options: &Params, access: &Access) -> Option<Thread> {
        self.thread(&format!("/comments/{}", sanitize_thing_id(id)?), options, access).await
    }

    pub async fn comment_thread(&self, post: &str, comment: &str, options: &Params, access: &Access) -> Option<Thread> {
        let pathname = format!("/comments/{}/comment/{}", sanitize_thing_id(post)?, sanitize_thing_id(comment)?);
        self.thread(&pathname, options, access).await
    }

    pub async fn more_comments(
        &self,
        id: &str,
        children: &[String],
        sort: &str,
        access: &Access,
    ) -> Option<Vec<Value>> {
        if !is_short_id(id)
            || children.is_empty()
            || children.len() > MORE_COMMENTS_LIMIT
            || !children.iter().all(|child| is_short_id(child))
        {
            return None;
        }
        let params = Params::from([("api_type", "json")])
            .with("link_id", format!("t3_{id}"))
            .with("children", children.join(","))
            .with("sort", comment_sort(Some(sort)));
        with_fallback!(self, access, |fetch| self.read_more_comments(&params, fetch).await)
    }

    async fn read_more_comments(&self, params: &Params, fetch: &Fetch) -> Option<Vec<Value>> {
        let host = fetch.host();
        let pathname =
            if fetch.uses_cookie() { "/api/morechildren.api".into() } else { json_path("/api/morechildren", host) };
        let url = reddit_url(host, &pathname, params)?;
        let failed = || {
            crate::warn!("Reddit load-more request failed", json!({ "host": url.host_str() }));
        };
        let Some(response) = self.request(Request::get(url.as_str()), fetch).await else {
            failed();
            return None;
        };
        if !response.ok() {
            crate::warn!(
                "Reddit refused a load-more request",
                json!({ "host": url.host_str(), "status": response.status() })
            );
            return None;
        }
        let Ok(body) = response.json().await else {
            failed();
            return None;
        };
        let answer = body.at("json");
        if !answer.items("errors").is_empty() {
            return None;
        }
        let things = answer.at("data").get("things")?.as_array()?;
        let usable = |thing: &Value| matches!(kind(thing), "t1" | "more") && thing.at("data").at("id").is_string();
        things.iter().all(usable).then(|| things.clone())
    }

    /// A share link (/r/x/s/AbC123) doesn't name its post: www.reddit.com
    /// answers one, signed out, with a redirect to the post's permalink;
    /// old.reddit.com sends it to the login page (both seen 2026-11-30).
    /// Resolves to that permalink, or None. Both names go into the address, so
    /// they have to be checked first.
    pub async fn resolve_share_link(&self, subreddit: &str, share_id: &str) -> Option<String> {
        let fetch = Fetch { manual_redirects: true, ..Fetch::default() };
        let url = format!("{WWW_HOST}/r/{subreddit}/s/{share_id}");
        let response = self.request(Request::get(url), &fetch).await?;
        if let Some(location) = response.header("location").filter(|_| response.is_redirect()) {
            return Some(location.to_string());
        }
        crate::warn!(
            "Reddit didn't resolve a share link",
            json!({ "host": "www.reddit.com", "status": response.status() })
        );
        None
    }
}

/// A search for communities and posts answers with a listing of each.
fn search_results(json: &Value) -> Option<Listing> {
    if !json.is_array() {
        return listing(json);
    }
    let mut results = listing(json.get(0)?)?;
    let posts = listing(json.get(1)?)?;
    results.items.extend(posts.items);
    results.after = posts.after;
    Some(results)
}

fn read_write_answer(action: &str, bare: bool, result: &Value) -> Result<Written, WriteError> {
    let answer = result.at("json");
    if let Some(error) = answer.items("errors").first() {
        let code = error.get(0).and_then(Value::as_str).unwrap_or("");
        let known = (1..=60).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_uppercase() || b == b'_');
        return Err(WriteError {
            message: if known {
                format!("Reddit declined the action ({code}).")
            } else {
                "Reddit declined the action.".into()
            },
            status: 422,
        });
    }
    if bare {
        // {} or { json: { errors: [] } }
        let confirmed = result.as_object().is_some_and(|fields| fields.is_empty() || answer.at("errors").is_array());
        return if confirmed { Ok(Written::default()) } else { Err(WriteError::unconfirmed()) };
    }
    let data = answer.at("data");
    // oauth.reddit.com sends a new or edited comment, or an edited post, back
    // whole, so it can be shown without a read. Old reddit sends its fullname
    // and its own markup instead (seen 2026-12-02); written_thing reads that
    // one.
    let thing = data.items("things").first().filter(|_| matches!(action, "comment" | "editusertext"));
    let reported = if action == "submit" {
        data.at("id")
    } else {
        thing.map_or(&crate::js::NULL, |thing| thing.at("data").at("id"))
    };
    let mut id = reported.as_str().unwrap_or("");
    if thing.is_some() {
        id = id.strip_prefix("t1_").or_else(|| id.strip_prefix("t3_")).unwrap_or(id);
    }
    if id.len() > 20 || !crate::utils::is_base36(id) {
        return Err(WriteError::unconfirmed());
    }
    Ok(Written { id: id.to_string(), thing: thing.filter(|thing| matches!(kind(thing), "t1" | "t3")).cloned() })
}
