//! The functions the suite calls, by name. Their arguments come as a JSON
//! array.
use crate::render::render;
use crate::{Outcome, media};
use reddont::api_auth::{Sources, generate_key, redact_key};
use reddont::db::{Db, User};
use reddont::env;
use reddont::geddit::{Geddit, Thread};
use reddont::js::parse_int;
use reddont::jwt_key::{MIN_JWT_KEY_LENGTH, resolve_jwt_key};
use reddont::limits::{self, LoginLimits};
use reddont::media_proxy;
use reddont::oidc::{self, Oidc};
use reddont::params::Params;
use reddont::proxy_trust::{TrustedProxies, trust_proxy_setting};
use reddont::reddit_auth::{self, Access, Credential, Way};
use reddont::reddit_oauth;
use reddont::upstream::Upstream;
use reddont::utils::reddit_listing::{FeedQuery, Listing, is_recent_feed, parse_feed_query};
use reddont::utils::reddit_search::{Search, parse_search_query, search_href, search_request_options};
use reddont::utils::{assets, reddit_comments, reddit_feed, reddit_html, reddit_links, reddit_page, safe_redirect};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, UNIX_EPOCH};

type Work = Pin<Box<dyn Future<Output = Outcome> + Send>>;

/// The Reddit clients the suite made, by number.
static CLIENTS: Mutex<Vec<Geddit>> = Mutex::new(Vec::new());
static OIDC: LazyLock<Mutex<Arc<Oidc>>> = LazyLock::new(|| {
    // Off until the suite initializes it.
    let off = futures_now(Oidc::initialize(Upstream::new(true), ""));
    Mutex::new(Arc::new(off))
});
static LOGINS: LazyLock<LoginLimits> = LazyLock::new(LoginLimits::default);
static ASSETS: Mutex<Vec<assets::Assets>> = Mutex::new(Vec::new());

/// The result of a future that waits for nothing.
fn futures_now<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    match future.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(value) => value,
        std::task::Poll::Pending => panic!("the future waits for something"),
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

pub fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|item| item.as_str().map(String::from)).collect()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// `{ name: value }` as query parameters.
fn params(options: &Value) -> Params {
    let mut params = Params::new();
    for (name, value) in options.as_object().into_iter().flatten().filter(|(_, value)| !value.is_null()) {
        params.set(name, reddont::js::show(value));
    }
    params
}

/// The ways to reach Reddit: `{ authHeaders | oauthAppId, fallback }`.
fn access(options: &Value) -> Access {
    let mut ways = Vec::new();
    let mut way = options;
    while way.is_object() {
        if let Some(app) = way["oauthAppId"].as_str() {
            ways.push(Way::App(app.into()));
        } else if way["authHeaders"].is_object() {
            ways.push(Way::Headers(credential(&way["authHeaders"])));
        }
        way = &way["fallback"];
    }
    Access(ways)
}

fn credential(headers: &Value) -> Credential {
    let header = |name: &str| headers[name].as_str().map(String::from);
    Credential { authorization: header("authorization"), cookie: header("cookie") }
}

fn access_json(access: &Access) -> Value {
    access.0.iter().rev().fold(json!({}), |fallback, way| {
        let mut options = match way {
            Way::Headers(credential) => json!({ "authHeaders": credential.to_json() }),
            Way::App(app) => json!({ "oauthAppId": app }),
        };
        if fallback != json!({}) {
            options["fallback"] = fallback;
        }
        options
    })
}

fn listing_json(listing: Option<Listing>, items: &str) -> Value {
    listing.map_or(Value::Null, |listing| {
        let mut answer = Map::from_iter([("after".into(), json!(listing.after)), (items.into(), json!(listing.items))]);
        if items == "posts" {
            answer.insert("expiresAt".into(), json!(listing.expires_at));
        }
        Value::Object(answer)
    })
}

fn thread_json(thread: Option<Thread>) -> Value {
    thread.map_or(Value::Null, |thread| json!({ "submission": thread.submission, "comments": thread.comments }))
}

fn feed_query(query: &Value) -> FeedQuery {
    let field = |name: &str, usual: &str| query[name].as_str().unwrap_or(usual).to_string();
    FeedQuery {
        sort: field("sort", "hot"),
        t: field("t", "all"),
        view: field("view", "compact"),
        after: query["after"].as_str().map(String::from),
        count: query["count"].as_i64().unwrap_or(0),
    }
}

/// Reddit's answer to one listing request, from the test's own function.
async fn ask(upstream: &Upstream, callback: &str, options: &Params) -> Option<Listing> {
    let mut sent = Map::new();
    for name in ["limit", "sr_detail", "t", "after", "count"] {
        if let Some(value) = options.get(name) {
            let value = serde_json::from_str(value).ok().filter(|_| name != "after" && name != "t");
            sent.insert(name.into(), value.unwrap_or_else(|| json!(options.get(name))));
        }
    }
    let request = reddont::upstream::Request::post(callback, Value::Object(sent).to_string());
    let answer = upstream.send(request).await.ok()?.json().await.ok()?;
    Some(Listing {
        after: answer["after"].as_str().map(String::from),
        items: answer["posts"].as_array()?.clone(),
        expires_at: None,
    })
}

/// A user as the database keeps them, of which only the Reddit part is given.
fn reddit_user(user: &Value) -> User {
    let field = |name: &str| user[name].as_str().map(String::from);
    User {
        id: user["id"].as_i64().unwrap_or(0),
        reddit_auth_headers: field("redditAuthHeaders"),
        reddit_oauth_app_id: field("redditOAuthAppId"),
        reddit_auth_primary: field("redditAuthPrimary"),
        ..User::default()
    }
}

/// An empty database.
fn empty_db() -> &'static Db {
    static DB: LazyLock<Db> = LazyLock::new(|| {
        let dir = std::env::temp_dir().join(format!("reddont-bridge-{}", std::process::id()));
        let db = Db::open_in(dir.clone()).expect("the temporary folder is writable");
        // It's only read from here on, which needs no folder.
        let _ = std::fs::remove_dir_all(dir);
        db
    });
    &DB
}

/// Starts a function that waits for something. None when it doesn't.
pub fn start(name: &str, args: &Value) -> Option<Work> {
    let args = args.clone();
    if let Some(name) = name.strip_prefix("geddit.") {
        if matches!(name, "new" | "canonical_pages") {
            return None;
        }
        let client = CLIENTS.lock().unwrap()[args[0].as_u64()? as usize].clone();
        return Some(Box::pin(call_reddit(client, name.to_string(), args)));
    }
    Some(match name {
        "listing.browser" => Box::pin(async move {
            let upstream = Upstream::new(true);
            let query = feed_query(&args[1]);
            let recent_only = args[2] == true;
            let now = args[3].as_f64().unwrap_or(0.0);
            let page = reddont::browser_listing!(&query, recent_only, now, |options| {
                ask(&upstream, text(&args[0]), &options).await
            });
            Ok(listing_json(page, "posts"))
        }),
        "oidc.initialize" => Box::pin(async move {
            let oidc = Oidc::initialize(Upstream::new(true), text(&args[0])).await;
            let is_enabled = oidc.is_enabled();
            *OIDC.lock().unwrap() = Arc::new(oidc);
            Ok(json!(is_enabled))
        }),
        "oidc.finish" => {
            let oidc = OIDC.lock().unwrap().clone();
            Box::pin(async move {
                let field = |name: &str| args[1][name].as_str().ok_or_else(|| format!("the test gives no {name}"));
                let finished = oidc.finish(&args[0], field("state")?, field("nonce")?, field("code_verifier")?).await;
                let (tokens, claims) = finished.map_err(|error| error.to_string())?;
                let tokens = json!({ "refresh_token": tokens.refresh_token, "expires_at": tokens.expires_at });
                Ok(json!({ "tokenSet": tokens, "claims": claims }))
            })
        }
        "oidc.refresh" => {
            let oidc = OIDC.lock().unwrap().clone();
            Box::pin(async move {
                let refreshed = oidc.refresh(empty_db(), args[0].as_i64().unwrap_or(0)).await;
                Ok(json!(refreshed.map_err(|error| error.to_string())?))
            })
        }
        "app.start" => Box::pin(async move {
            let key = resolve_jwt_key(env::var("JWT_SECRET_KEY").as_deref())?;
            let app = reddont::app::App::start(key, false).await.map_err(|error| error.to_string())?;
            media::listen(reddont::web::server::router(Arc::new(app))).await
        }),
        "media.serve" => Box::pin(async move { media::serve(&args[0]).await }),
        _ => return None,
    })
}

async fn call_reddit(reddit: Geddit, name: String, args: Value) -> Outcome {
    let (a, b, c, d) = (&args[1], &args[2], &args[3], &args[4]);
    Ok(match name.as_str() {
        "submissions" => listing_json(reddit.submissions(text(a), text(b), &params(c), &access(d)).await, "posts"),
        "subreddit" => json!(reddit.subreddit(text(a), &access(b)).await),
        "saved_things" => json!(reddit.saved_things(&strings(a), &access(b)).await),
        "search_submissions" => listing_json(reddit.search_submissions(text(a), &params(b), &access(c)).await, "items"),
        "search_subreddits" => listing_json(reddit.search_subreddits(text(a), &params(b), &access(c)).await, "items"),
        "search_all" => listing_json(reddit.search_all(text(a), text(b), &params(c), &access(d)).await, "items"),
        "submission_comments" => thread_json(reddit.submission_comments(text(a), &params(b), &access(c)).await),
        "comment_thread" => thread_json(reddit.comment_thread(text(a), text(b), &params(c), &access(d)).await),
        "more_comments" => json!(reddit.more_comments(text(a), &strings(b), text(c), &access(d)).await),
        "account" => {
            let account = reddit.account(&credential(a)).await;
            account.map_or(Value::Null, |account| {
                json!({ "name": account.name, "postKarma": account.post_karma, "commentKarma": account.comment_karma })
            })
        }
        "account_page" => {
            let (after, count) = (d["after"].as_str(), d["count"].as_i64().unwrap_or(0));
            listing_json(reddit.account_page(text(a), text(b), &credential(c), after, count, 25).await, "items")
        }
        "write" => match reddit.write(text(a), &params(b), &credential(c)).await {
            Ok(written) => json!({ "id": written.id, "thing": written.thing }),
            Err(error) => json!({ "error": error.message, "status": error.status }),
        },
        _ => return Err(format!("The bridge has no function geddit.{name}")),
    })
}

fn search_json(search: &Search) -> Value {
    json!({
        "q": search.q, "sort": search.sort, "t": search.t, "subreddit": search.subreddit,
        "restrict": search.restrict, "nsfw": search.nsfw, "after": search.after, "count": search.count,
    })
}

pub fn search(search: &Value) -> Search {
    let field = |name: &str| text(&search[name]).to_string();
    Search {
        q: field("q"),
        sort: field("sort"),
        t: field("t"),
        subreddit: field("subreddit"),
        restrict: search["restrict"] == true,
        nsfw: search["nsfw"] == true,
        after: field("after"),
        count: search["count"].as_i64().unwrap_or(0),
    }
}

fn status_json(status: &reddit_auth::Status) -> Value {
    json!({ "configured": status.configured, "description": status.description })
}

fn path_of(value: &Value) -> PathBuf {
    PathBuf::from(text(value))
}

pub fn call(name: &str, args: &Value) -> Outcome {
    let (a, b, c, d) = (&args[0], &args[1], &args[2], &args[3]);
    Ok(match name {
        // Takes over the settings the call came with.
        "env.sync" => Value::Null,
        "render" => json!(render(text(a), b)?),
        "db.open" => {
            let opened = match a.as_str() {
                Some(dir) => Db::open_in(PathBuf::from(dir)),
                None => Db::open(),
            };
            json!(opened.map_err(|error| error.to_string())?.data_dir)
        }
        "logger.line" => {
            use reddont::logger::{Level, enabled, format_line};
            let levels = [Level::Debug, Level::Info, Level::Warn, Level::Error];
            let level = levels.into_iter().find(|level| level.name() == text(a)).ok_or("unknown level")?;
            json!(enabled(level).then(|| format_line(level, list(b))))
        }

        "api.whitelisted" => json!(Sources::read().allows(text(a))),
        "api.describe" => {
            let sources = Sources::read();
            json!({
                "configured": sources.configured,
                "disabled": sources.is_disabled(),
                "unrestricted": sources.is_unrestricted(),
                "description": sources.describe(),
            })
        }
        "api.redact" => json!(redact_key(text(a))),
        "api.generate" => json!(generate_key()),

        "jwt.min_length" => json!(MIN_JWT_KEY_LENGTH),
        "jwt.resolve" => {
            let key = resolve_jwt_key(a.as_str())?;
            json!({ "key": key.key, "generated": key.generated })
        }

        "limits.constants" => json!({
            "MAX_ENTRIES": limits::MAX_ENTRIES,
            "MAX_FAILURES_PER_ADDRESS": limits::MAX_FAILURES_PER_ADDRESS,
            "MAX_FAILURES_PER_USERNAME": limits::MAX_FAILURES_PER_USERNAME,
            "WINDOW_MS": limits::WINDOW_MS,
        }),
        "limits.blocked" => json!(LOGINS.is_blocked(text(a), text(b), c.as_f64().unwrap_or(0.0))),
        "limits.fail" => json!(LOGINS.record_failure(text(a), text(b), c.as_f64().unwrap_or(0.0))),
        "limits.fail_each" => {
            strings(a).iter().for_each(|address| LOGINS.record_failure(address, text(b), c.as_f64().unwrap_or(0.0)));
            Value::Null
        }
        "limits.clear" => json!(LOGINS.clear(text(a), text(b))),
        "limits.reset" => json!(LOGINS.reset()),
        "limits.tracked" => json!(LOGINS.tracked_entries()),

        "proxies.setting" => json!(trust_proxy_setting(*a == true)),
        "proxies.client_address" => {
            let proxies = TrustedProxies::compile(&strings(a))?;
            json!(proxies.client_address(text(b), c.as_str()))
        }

        "assets.new" => {
            let roots = list(a).iter().map(|root| (text(&root[0]).to_string(), path_of(&root[1]))).collect();
            let mut all = ASSETS.lock().unwrap();
            all.push(assets::Assets::new(roots));
            json!(all.len() - 1)
        }
        "assets.url" => json!(ASSETS.lock().unwrap()[a.as_u64().unwrap_or(0) as usize].asset_url(text(b))),
        "assets.cache_control" => {
            let all = ASSETS.lock().unwrap();
            let is_current = all[a.as_u64().unwrap_or(0) as usize].is_current(Path::new(text(b)), c.as_str());
            json!(is_current.then_some(assets::KEPT))
        }

        "html.unescape_self_text" => {
            let mut post = a.clone();
            reddit_html::unescape_self_text(&mut post);
            post
        }
        "links.local" => json!(reddit_links::local_reddit_path(text(a))),
        "links.localize" => json!(reddit_links::localize_reddit_links(text(a))),
        "redirects.target" => json!(safe_redirect::safe_redirect_target(a.as_str(), safe_redirect::FALLBACK)),
        "comments.expand" => {
            let count = c.as_f64().unwrap_or(0.0);
            json!(reddit_comments::expand_more_comments(list(a), &strings(b), text(d), count))
        }
        "pages.read" => reddit_page::read_listing_page(text(a)).map_or(
            Value::Null,
            |page| json!({ "names": page.names, "communities": page.communities, "after": page.after }),
        ),

        "feeds.submissions" => {
            json!(reddit_feed::build_submissions_feed(list(a), text(b), text(c), d, text(&args[4])))
        }
        "feeds.comments" => json!(reddit_feed::build_comments_feed(a, list(b), text(c), text(d))),
        "feeds.flatten" => json!(reddit_feed::flatten_comments(list(a))),
        "feeds.date" => json!(reddit_feed::feed_date(a.as_f64())),

        "listing.is_recent" => json!(is_recent_feed(text(a))),
        "listing.parse" => {
            let query = parse_feed_query(a, *b == true);
            let mut parsed = json!({ "sort": query.sort, "t": query.t, "view": query.view });
            if let Some(after) = query.after {
                (parsed["after"], parsed["count"]) = (after.into(), query.count.into());
            }
            parsed
        }
        "search.parse" => search_json(&parse_search_query(a)),
        "search.options" => {
            let options = search_request_options(&search(a));
            let names = ["sort", "t", "include_over_18", "restrict_sr", "type", "after", "count"];
            let set = names.into_iter().filter_map(|name| {
                let value = options.get(name)?;
                let value = if name == "count" { json!(parse_int(value)) } else { json!(value) };
                Some((name.to_string(), value))
            });
            Value::Object(set.collect())
        }
        "search.href" => json!(search_href(&search(a), text(b))),
        "search.first_page" => search_json(&search(a).first_page()),

        "auth.normalize_input" => {
            let credential = reddit_auth::normalize_input(text(a), b.as_str().unwrap_or("auto"));
            json!(credential.map_err(|error| error.to_string())?.map(|credential| credential.to_json()))
        }
        "auth.read_stored" => {
            let credential = reddit_auth::read_stored(text(a)).map_err(|error| error.to_string())?;
            json!(credential.map(|credential| credential.to_json()))
        }
        "auth.serialize" => json!(reddit_auth::serialize(&credential(a)).map_err(|error| error.to_string())?),
        "auth.status" => status_json(&reddit_auth::credential_status(a.as_str()).map_err(|error| error.to_string())?),
        "auth.app_status" => status_json(&reddit_auth::app_status(a.as_str())),
        "auth.primary" => json!(reddit_auth::normalize_primary(a.as_str())),
        "auth.access" => access_json(&Access::of(empty_db(), &reddit_user(a)).map_err(|error| error.to_string())?),
        "auth.is_authenticated" => json!(access(a).is_authenticated()),
        "auth.plan" => {
            json!(reddit_auth::describe_plan(empty_db(), &reddit_user(a)).map_err(|error| error.to_string())?)
        }
        "oauth.normalize" => json!(reddit_oauth::normalize_app_id(text(a)).map_err(|error| error.to_string())?),
        "oauth.instance_app" => json!(reddit_oauth::instance_app_id()),
        "oauth.is_on" => json!(reddit_oauth::is_instance_app_on()),

        "geddit.new" => {
            let mut clients = CLIENTS.lock().unwrap();
            clients.push(Geddit::new(Upstream::new(true)));
            json!(clients.len() - 1)
        }
        "geddit.canonical_pages" => {
            json!(CLIENTS.lock().unwrap()[a.as_u64().unwrap_or(0) as usize].canonical_pages())
        }

        "oidc.enabled" => json!(OIDC.lock().unwrap().is_enabled()),
        "oidc.start" => {
            let sign_in = OIDC.lock().unwrap().start().map_err(|error| error.to_string())?;
            json!({
                "authorizationUrl": sign_in.authorization_url,
                "state": sign_in.state,
                "nonce": sign_in.nonce,
                "code_verifier": sign_in.code_verifier,
            })
        }
        "oidc.encrypt" => json!(OIDC.lock().unwrap().encrypt(text(a))),
        "oidc.decrypt" => json!(OIDC.lock().unwrap().decrypt(text(a)).map_err(|error| error.to_string())?),
        "oidc.groups" => json!(oidc::groups_from_claims(a)),
        "oidc.allowed" => json!(oidc::is_allowed_by_groups(&strings(a))),
        "oidc.admin" => json!(oidc::is_admin_from_claims(a, &strings(b))),
        "oidc.username" => json!(oidc::username_from_claims(a)),

        "media.hosts" => json!(media_proxy::MEDIA_HOSTS),
        "media.config" => {
            let config = media_proxy::Config::read(Path::new(text(a)));
            let mode = config.mode.map(|mode| match mode {
                media_proxy::Mode::Stream => "stream",
                media_proxy::Mode::Disk => "disk",
            });
            json!({
                "mode": mode,
                "cacheDir": config.cache_dir,
                "cacheHours": config.cache_hours,
                "warnings": config.warnings,
            })
        }
        "media.proxied" => json!(media_proxy::proxied_media_url(text(a))),
        "media.upstream" => json!(media_proxy::upstream_media_url(text(a))),
        "media.type" => json!(media_proxy::media_content_type(a.as_str())),
        "media.sweep" => {
            let milliseconds = |value: &Value| Duration::from_millis(value.as_f64().unwrap_or(0.0) as u64);
            let swept = media_proxy::sweep(Path::new(text(a)), milliseconds(b), UNIX_EPOCH + milliseconds(c));
            json!(swept.map_err(|error| error.to_string())?)
        }
        "media.schedule" => {
            json!(media_proxy::schedule_sweeps(path_of(a), b.as_f64().unwrap_or(0.0)).is_some())
        }
        _ => return Err(format!("The bridge has no function {name}")),
    })
}
