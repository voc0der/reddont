//! The key-authenticated API: listings, comments and searches as JSON or Atom
//! feeds, for scripts and feed readers.
use crate::api_auth::{Sources, key_of, redact_key, user_of};
use crate::db::User;
use crate::geddit::sanitize_thing_id;
use crate::js::{Json, NULL, date, iso_time, now_ms, parse_int, truthy};
use crate::params::Params;
use crate::reddit_auth::Access;
use crate::utils::reddit_feed::{build_comments_feed, build_search_feed, build_submissions_feed, flatten_comments};
use crate::utils::reddit_html::unescape_self_text;
use crate::utils::{first_text, is_word, sanitize_subreddit_path};
use crate::web::{Halt, Outcome, Reply, Request, decode_path, over_budget, with_budget};
use serde_json::{Map, Value, json};
use url::Url;

pub const PREFIX: &str = "/api/v1";
const SORTS: [&str; 6] = ["best", "controversial", "hot", "new", "rising", "top"];
const TIMES: [&str; 6] = ["hour", "day", "week", "month", "year", "all"];
const MAX_LIMIT: i64 = 100;
const DEFAULT_LIMIT: i64 = 25;

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Feed,
    Json,
}

fn error(status: u16, code: &str, message: &str) -> Reply {
    Reply::json(&json!({ "error": code, "message": message })).with_status(status)
}

fn bad_request(message: &str) -> Reply {
    error(400, "bad_request", message)
}

fn upstream_failure() -> Reply {
    error(502, "upstream_error", "Reddit request failed or returned no data.")
}

/// Answers a request below PREFIX. The API exists only for the addresses
/// API_WHITELIST names. That's the direct peer, never X-Forwarded-For: a
/// forwarded header is the sender's to choose, and the whitelist is the only
/// thing standing between the internet and a key-guessing surface.
pub async fn answer(request: &Request) -> Outcome {
    let source = &request.peer;
    if !Sources::read().allows(source) {
        crate::warn!(
            "Rejected API request from non-whitelisted source",
            json!({ "sourceIp": source, "path": redact_key(&request.url) })
        );
        let refusal = json!({
            "error": "forbidden",
            "message": "API access is not enabled for this source address. Add it to API_WHITELIST.",
            "source": source,
        });
        return Ok(Reply::json(&refusal).with_status(403));
    }
    let budget = request.app.api_limit.count(source, now_ms());
    if budget.exceeded {
        let refusal = error(429, "rate_limited", "Too many API requests, please try again later.");
        return Ok(over_budget(refusal, &budget));
    }
    let reply = match route(request).await {
        Ok(reply) => reply,
        Err(Halt::Reply(reply)) => *reply,
        Err(Halt::Failed(failure)) => {
            crate::error!(format!("API request failed: {}", redact_key(&request.url)), failure);
            error(500, "internal_error", "Failed to handle API request.")
        }
    };
    Ok(with_budget(reply, &budget))
}

/// The account whose key came with the request.
fn key_holder(request: &Request) -> Result<User, Halt> {
    let Some(key) = key_of(request) else {
        let message = "Missing API key. Send it as X-API-Key, Authorization: Bearer, or ?api_key=.";
        return Err(error(401, "unauthorized", message).into());
    };
    let user = user_of(request, key).map_err(|failure| {
        crate::error!("Failed to look up API key", failure.to_string());
        error(500, "internal_error", "Failed to validate API key.")
    })?;
    user.ok_or_else(|| {
        crate::warn!(
            "Rejected API request with unknown key",
            json!({ "sourceIp": request.peer, "path": redact_key(&request.url) })
        );
        error(401, "unauthorized", "Invalid API key.").into()
    })
}

/// A name with the format its ending asks for: "new.rss". Without one, ?format=
/// decides, and JSON is usual.
fn split_format<'a>(request: &Request, name: &'a str) -> (&'a str, Format) {
    let ending = name.len().checked_sub(4).and_then(|at| Some((name.get(..at)?, name.get(at..)?)));
    let long = name.len().checked_sub(5).and_then(|at| Some((name.get(..at)?, name.get(at..)?)));
    match (ending, long) {
        (Some((stem, ending)), _) if !stem.is_empty() && ending.eq_ignore_ascii_case(".rss") => (stem, Format::Feed),
        (_, Some((stem, ending))) if !stem.is_empty() && ending.eq_ignore_ascii_case(".atom") => (stem, Format::Feed),
        (_, Some((stem, ending))) if !stem.is_empty() && ending.eq_ignore_ascii_case(".json") => (stem, Format::Json),
        _ => match request.param("format") {
            Some("rss" | "atom") => (name, Format::Feed),
            _ => (name, Format::Json),
        },
    }
}

async fn route(request: &Request) -> Outcome {
    let path = &request.path()[PREFIX.len()..];
    let path = path.strip_suffix('/').unwrap_or(path);
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let unknown = || {
        let message = format!("Unknown API endpoint: {} {}", request.method, redact_key(&request.url));
        Ok(error(404, "not_found", &message))
    };
    let is_read = matches!(request.method.as_str(), "GET" | "HEAD");
    // Unauthenticated, but still whitelisted, so scripts can check that their
    // address passes before worrying about keys.
    if is_read && parts.len() == 1 && parts[0].eq_ignore_ascii_case("health") {
        return Ok(Reply::json(&json!({ "ok": true, "service": "reddont", "source": request.peer })));
    }
    let user = key_holder(request)?;
    let Some((last, before)) = parts.split_last().filter(|_| is_read) else { return unknown() };
    let (name, format) = split_format(request, last);
    let api = Api { request, access: Access::of(&request.app.db, &user)?, user, format };
    let before: Vec<String> = before.iter().map(|part| part.to_lowercase()).collect();
    let before: Vec<&str> = before.iter().map(String::as_str).collect();
    let (last, name) = (last.to_lowercase(), name.to_string());
    match (&before[..], name.to_lowercase().as_str()) {
        ([], _) if last == "whoami" => api.whoami(),
        ([], _) if last == "subscriptions" => api.subscriptions(),
        ([], "home") => api.home().await,
        ([], "search") => api.search().await,
        (["comments"], _) => api.comments(&decode_path(&name)?).await,
        (["r", _], "about") if last == "about" || last == "about.json" => api.about(&decode_path(parts[1])?).await,
        (["r", _], _) => api.community(&decode_path(parts[1])?, Some(&decode_path(&name)?)).await,
        (["r"], _) => api.community(&decode_path(&name)?, None).await,
        _ => unknown(),
    }
}

/// Only listing parameters Reddit understands go on to it.
fn listing_options(query: &Value) -> Params {
    let limit =
        query.get("limit").and_then(|_| first_text(query, "limit")).and_then(parse_int).unwrap_or(DEFAULT_LIMIT);
    let mut options = Params::new().with("limit", limit.clamp(1, MAX_LIMIT).to_string());
    for name in ["after", "before"] {
        if let Some(cursor) = first_text(query, name).filter(|cursor| is_word(cursor)) {
            options.set(name, cursor);
        }
    }
    let time = first_text(query, "t").map(str::to_lowercase).filter(|time| TIMES.contains(&time.as_str()));
    if let Some(time) = time {
        options.set("t", time);
    }
    options
}

/// Builds a JSON object from a post's or comment's fields.
struct Fields<'a> {
    data: &'a Value,
    fields: Map<String, Value>,
}

impl<'a> Fields<'a> {
    fn of(thing: &'a Value) -> Self {
        Fields { data: if thing.is("data") { thing.at("data") } else { thing }, fields: Map::new() }
    }

    /// Copies fields as they are, leaving out those Reddit left out.
    fn copy(mut self, names: &[&str]) -> Self {
        for name in names {
            if let Some(value) = self.data.get(name) {
                self.fields.insert((*name).into(), value.clone());
            }
        }
        self
    }

    fn set(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.fields.insert(name.into(), value.into());
        self
    }

    /// Copies a field, or `without` where it's missing or empty.
    fn copy_or(self, name: &str, without: Value) -> Self {
        let value = Some(self.data.at(name)).filter(|value| truthy(value)).cloned().unwrap_or(without);
        self.set(name, value)
    }

    fn flags(mut self, names: &[&str]) -> Self {
        for name in names {
            let is_on = self.data.is(name);
            self = self.set(name, is_on);
        }
        self
    }

    fn permalink(self) -> Self {
        let permalink = self.data.text("permalink").map(|path| format!("https://www.reddit.com{path}"));
        self.set("permalink", permalink)
    }

    fn created(self) -> Self {
        let created = self.data.at("created_utc").as_f64().and_then(date).map(iso_time);
        self.copy(&["created_utc"]).set("created_iso", created)
    }

    fn build(self) -> Value {
        Value::Object(self.fields)
    }
}

fn post_json(post: &Value) -> Value {
    let fields = Fields::of(post);
    let data = fields.data;
    let url = data.text("url_overridden_by_dest").or(data.text("url")).map(String::from);
    let is_web = |url: &&str| {
        let start = url.to_lowercase();
        start.starts_with("http://") || start.starts_with("https://")
    };
    let thumbnail = data.text("thumbnail").filter(is_web).map(String::from);
    fields
        .copy(&["id", "name", "title", "author", "subreddit"])
        .permalink()
        .set("url", url)
        .copy_or("domain", Value::Null)
        .created()
        .copy(&["score", "upvote_ratio", "num_comments"])
        .flags(&["over_18", "spoiler", "stickied", "is_self"])
        .copy_or("link_flair_text", Value::Null)
        .set("thumbnail", thumbnail)
        .copy_or("selftext", json!(""))
        .copy_or("selftext_html", Value::Null)
        .build()
}

fn comment_json(comment: &Value) -> Value {
    let fields = Fields::of(comment);
    let depth = fields.data.at("depth").clone();
    fields
        .copy(&["id", "name", "author"])
        .copy_or("body", json!(""))
        .copy_or("body_html", Value::Null)
        .copy(&["score"])
        .created()
        .set("depth", depth)
        .flags(&["is_submitter", "stickied"])
        .permalink()
        .build()
}

/// One request's caller and what they asked for.
struct Api<'r> {
    request: &'r Request,
    user: User,
    access: Access,
    format: Format,
}

impl Api<'_> {
    /// Whether the caller wants Reddit's own records.
    fn wants_raw(&self) -> bool {
        matches!(self.request.param("raw"), Some("1" | "true"))
    }

    fn posts_json(&self, posts: Vec<Value>) -> Value {
        if self.wants_raw() { Value::Array(posts) } else { posts.iter().map(post_json).collect() }
    }

    /// The feed's own address. Feed readers store it, so the key never goes in.
    fn self_url(&self) -> String {
        let protocol = if self.request.is_secure() { "https" } else { "http" };
        let host = self.request.header("host").unwrap_or("localhost");
        let Ok(base) = Url::parse(&format!("{protocol}://{host}")) else { return redact_key(&self.request.url) };
        let Ok(mut url) = base.join(&self.request.url) else { return redact_key(&self.request.url) };
        let is_key = |name: &str| name == "api_key" || name == "key";
        if url.query_pairs().any(|(name, _)| is_key(&name)) {
            let kept: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(name, _)| !is_key(name))
                .map(|(n, v)| (n.into_owned(), v.into_owned()))
                .collect();
            url.set_query(None);
            if !kept.is_empty() {
                url.query_pairs_mut().extend_pairs(kept);
            }
        }
        url.into()
    }

    fn whoami(&self) -> Outcome {
        Ok(Reply::json(&json!({
            "id": self.user.id,
            "username": self.user.username,
            "isAdmin": self.user.is_admin,
            "source": self.request.peer,
        })))
    }

    fn subscriptions(&self) -> Outcome {
        let names = self.request.app.db.subscriptions_by_name(self.user.id)?;
        Ok(Reply::json(&json!({ "count": names.len(), "subscriptions": names })))
    }

    /// The caller's subscriptions as one feed.
    async fn home(&self) -> Outcome {
        let names = self.request.app.db.subscriptions(self.user.id)?;
        let names: Vec<String> =
            names.iter().map(|name| sanitize_subreddit_path(name)).filter(|name| !name.is_empty()).collect();
        let subreddit = if names.is_empty() { "all".into() } else { names.join("+") };
        self.submissions(&subreddit, &self.sort()).await
    }

    /// The sort in the query, or "hot".
    fn sort(&self) -> String {
        let asked = self.request.param("sort").map(|sort| sort.trim().to_lowercase());
        asked.filter(|sort| SORTS.contains(&sort.as_str())).unwrap_or_else(|| "hot".into())
    }

    async fn community(&self, name: &str, sort: Option<&str>) -> Outcome {
        let subreddit = sanitize_subreddit_path(name);
        if subreddit.is_empty() {
            return Ok(bad_request("Invalid subreddit."));
        }
        // A sort in the path is explicit, so an unknown one is refused rather
        // than quietly answered with a different listing.
        let sort = match sort {
            None => self.sort(),
            Some(sort) if SORTS.contains(&sort.to_lowercase().as_str()) => sort.to_lowercase(),
            Some(sort) => {
                return Ok(bad_request(&format!("Unknown sort \"{sort}\". Use one of: {}.", SORTS.join(", "))));
            }
        };
        self.submissions(&subreddit, &sort).await
    }

    async fn submissions(&self, subreddit: &str, sort: &str) -> Outcome {
        let reddit = &self.request.app.reddit;
        let options = listing_options(&self.request.query);
        let is_feed = self.format == Format::Feed;
        let about = async {
            if is_feed && !subreddit.contains('+') { reddit.subreddit(subreddit, &self.access).await } else { None }
        };
        let (listing, about) = tokio::join!(reddit.submissions(sort, subreddit, &options, &self.access), about);
        let Some(mut listing) = listing else { return Ok(upstream_failure()) };
        // Feeds decode the HTML themselves; decoding it here too would unescape
        // a post's body twice and turn quoted markup into live markup.
        if is_feed {
            let about = about.as_ref().unwrap_or(&NULL);
            return Ok(Reply::feed(build_submissions_feed(&listing.items, subreddit, sort, about, &self.self_url())));
        }
        listing.items.iter_mut().for_each(unescape_self_text);
        Ok(Reply::json(&json!({
            "kind": "listing",
            "subreddit": subreddit,
            "sort": sort,
            "after": listing.after.filter(|after| !after.is_empty()),
            "count": listing.items.len(),
            "posts": self.posts_json(listing.items),
        })))
    }

    async fn comments(&self, id: &str) -> Outcome {
        let id = id.trim();
        let Some(id) = sanitize_thing_id(id.strip_prefix("t3_").unwrap_or(id)) else {
            return Ok(bad_request("Invalid submission id."));
        };
        let options = listing_options(&self.request.query);
        let options = Params::new().with("limit", options.get("limit").unwrap_or_default());
        let thread = self.request.app.reddit.submission_comments(id, &options, &self.access).await;
        let Some(mut thread) = thread else { return Ok(upstream_failure()) };
        if self.format == Format::Feed {
            return Ok(Reply::feed(build_comments_feed(&thread.submission, &thread.comments, &self.self_url(), id)));
        }
        unescape_self_text(&mut thread.submission);
        let (submission, comments) = if self.wants_raw() {
            (thread.submission, Value::Array(thread.comments))
        } else {
            let comments = flatten_comments(&thread.comments).into_iter().map(comment_json).collect();
            (post_json(&thread.submission), comments)
        };
        Ok(Reply::json(&json!({ "kind": "comments", "id": id, "submission": submission, "comments": comments })))
    }

    async fn search(&self) -> Outcome {
        let request = self.request;
        let Some(query) = request.param("q").map(str::trim).filter(|query| !query.is_empty()) else {
            return Ok(bad_request("Missing search query `q`."));
        };
        let subreddit = sanitize_subreddit_path(request.param("subreddit").unwrap_or(""));
        let mut options = listing_options(&request.query);
        let is_sort = |sort: &&str| sort.len() <= 20 && sort.bytes().all(|b| b.is_ascii_lowercase());
        if let Some(sort) = request.param("sort").filter(is_sort) {
            options.set("sort", sort);
        }
        let reddit = &request.app.reddit;
        let results = if subreddit.is_empty() {
            reddit.search_submissions(query, &options, &self.access).await
        } else {
            // Without a type, the results mix subreddits and users into what
            // callers read as posts.
            let options = options.with("restrict_sr", "on").with("type", "link");
            reddit.search_all(query, &subreddit, &options, &self.access).await
        };
        let Some(mut results) = results else { return Ok(upstream_failure()) };
        if self.format == Format::Feed {
            return Ok(Reply::feed(build_search_feed(&results.items, query, &subreddit, &self.self_url())));
        }
        results.items.iter_mut().for_each(unescape_self_text);
        Ok(Reply::json(&json!({
            "kind": "search",
            "query": query,
            "subreddit": Some(subreddit).filter(|name| !name.is_empty()),
            "after": results.after.filter(|after| !after.is_empty()),
            "count": results.items.len(),
            "results": self.posts_json(results.items),
        })))
    }

    /// JSON only; there is no feed form.
    async fn about(&self, name: &str) -> Outcome {
        let subreddit = sanitize_subreddit_path(name);
        if subreddit.is_empty() || subreddit.contains('+') {
            return Ok(bad_request("Invalid subreddit."));
        }
        let about = self.request.app.reddit.subreddit(&subreddit, &self.access).await;
        let Some(about) = about.filter(truthy) else { return Ok(upstream_failure()) };
        if self.wants_raw() {
            return Ok(Reply::json(&about));
        }
        Ok(Reply::json(&json!({
            "kind": "about",
            "name": about.text("display_name").unwrap_or(&subreddit),
            "title": about.text("title"),
            "public_description": about.text("public_description"),
            "subscribers": about.at("subscribers"),
            "active_user_count": about.at("active_user_count"),
            "over18": about.is("over18"),
            "created_utc": about.at("created_utc"),
            "url": about.text("url").map(|path| format!("https://www.reddit.com{path}")),
        })))
    }
}
