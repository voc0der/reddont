//! Serves Reddit's images and video from reddont's own origin when MEDIA_PROXY
//! is set, so readers' browsers never contact Reddit's media hosts (#92). Pages
//! then load /proxy/<host>/<path>, which keeps Reddit's path: the relative
//! segment paths inside v.redd.it's DASH and HLS manifests resolve back through
//! the proxy, so the manifests need no rewriting.
//!
//! MEDIA_PROXY=stream passes each response through as it arrives.
//! MEDIA_PROXY=disk downloads each file once into MEDIA_CACHE_DIR and serves
//! the copy, deleting copies older than MEDIA_CACHE_HOURS.
use crate::crypto::{hex, random_bytes, sha256};
use crate::env;
use crate::geddit::BROWSER_USER_AGENT;
use crate::js::{Json, decode_component, encode_component, parse_number, show_number};
use crate::upstream::{self, Request, Upstream};
use crate::web::files;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Response, StatusCode, header};
use futures_util::future::{BoxFuture, Shared};
use futures_util::{FutureExt, StreamExt, TryStreamExt, stream};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::task::JoinHandle;
use url::Url;

pub const PREFIX: &str = "/proxy";

/// The only hosts the proxy fetches from, so it can't be used to reach others.
pub const MEDIA_HOSTS: [&str; 9] = [
    "i.redd.it",
    "preview.redd.it",
    "external-preview.redd.it",
    "v.redd.it",
    "a.thumbs.redditmedia.com",
    "b.thumbs.redditmedia.com",
    "emoji.redditmedia.com",
    "styles.redditmedia.com",
    "www.redditstatic.com",
];

/// Images, video, audio and video manifests keep the type Reddit sends.
/// Anything else, such as an HTML error page, goes out as a download so it
/// can't render as a page on reddont's origin.
const MANIFEST_TYPES: [&str; 3] = ["application/dash+xml", "application/x-mpegurl", "application/vnd.apple.mpegurl"];

/// Range headers make video seeking work; Reddit's caching headers let browsers
/// and a caching reverse proxy keep the files.
const FORWARDED_REQUEST_HEADERS: [&str; 4] = ["Range", "If-Range", "If-None-Match", "If-Modified-Since"];
const FORWARDED_RESPONSE_HEADERS: [HeaderName; 6] = [
    header::CONTENT_RANGE,
    header::ACCEPT_RANGES,
    header::CACHE_CONTROL,
    header::EXPIRES,
    header::LAST_MODIFIED,
    header::ETAG,
];

/// A proxied file opened on its own gets a sandbox, so even an SVG can't run
/// script on reddont's origin.
const SANDBOX_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

/// Only the wait for Reddit's response headers is limited; a long video keeps
/// streaming after them.
const HEADERS_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_CACHE_HOURS: f64 = 24.0;
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);

static MEDIA_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?i)https?://([^/?#]+)(/[^#]*)?$").expect("the pattern is valid"));
static MEDIA_TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(image|video|audio)/[a-z0-9.+-]+$").expect("the pattern is valid"));
/// A cached file, its metadata, or a download a crash left behind.
static CACHE_FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9a-f]{64}(\.json|\.[0-9a-f-]{36}\.tmp)?$").expect("the pattern is valid"));

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Stream,
    Disk,
}

/// MEDIA_PROXY, MEDIA_CACHE_DIR and MEDIA_CACHE_HOURS. Without a mode, media
/// loads from Reddit directly.
#[derive(Debug, PartialEq)]
pub struct Config {
    pub mode: Option<Mode>,
    pub cache_dir: PathBuf,
    pub cache_hours: f64,
    pub warnings: Vec<String>,
}

impl Config {
    pub fn read(data_dir: &Path) -> Config {
        let setting = env::var("MEDIA_PROXY").unwrap_or_default();
        let cache_dir = env::non_empty("MEDIA_CACHE_DIR").map_or_else(|| data_dir.join("media-cache"), PathBuf::from);
        let mut config = Config {
            mode: None,
            cache_dir: std::path::absolute(&cache_dir).unwrap_or(cache_dir),
            cache_hours: DEFAULT_CACHE_HOURS,
            warnings: Vec::new(),
        };
        match setting.trim().to_lowercase().as_str() {
            "stream" => config.mode = Some(Mode::Stream),
            "disk" => config.mode = Some(Mode::Disk),
            "" | "off" | "false" | "0" => {}
            _ => config.warnings.push(format!(
                "MEDIA_PROXY must be stream or disk, not {}; media loads from Reddit directly.",
                json!(setting)
            )),
        }
        if let Some(hours) = env::trimmed("MEDIA_CACHE_HOURS") {
            let hours = parse_number(&hours);
            if hours.is_finite() && hours >= 0.0 {
                config.cache_hours = hours;
            } else {
                config.warnings.push(format!(
                    "MEDIA_CACHE_HOURS must be a number of hours, or 0 to keep files; using {DEFAULT_CACHE_HOURS}."
                ));
            }
        }
        config
    }
}

/// The /proxy path for a Reddit media URL. Any other URL, including a relative
/// one, comes back unchanged.
pub fn proxied_media_url(url: &str) -> String {
    let proxied = MEDIA_URL.captures(url).and_then(|found| {
        let host = found[1].to_lowercase();
        let path = found.get(2).map_or("/", |path| path.as_str());
        MEDIA_HOSTS.contains(&host.as_str()).then(|| format!("{PREFIX}/{host}{path}"))
    });
    proxied.unwrap_or_else(|| url.to_string())
}

/// The Reddit URL a request below /proxy stands for, or None for a host that
/// isn't in MEDIA_HOSTS. The host comes from the list itself. Each path segment
/// is decoded and encoded again, so a "/", "?", "#" or "@" from the request
/// reaches Reddit only as part of a name, while Reddit's own percent-encoding
/// (a non-ASCII preview slug's, say) comes through as it was. The query keeps
/// its literal "?".
pub fn upstream_media_url(request_url: &str) -> Option<String> {
    let (path, query) = match request_url.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (request_url, None),
    };
    if request_url.contains('#') {
        return None;
    }
    let (requested, path) = path.strip_prefix('/')?.split_once('/')?;
    let host = MEDIA_HOSTS.into_iter().find(|host| requested.eq_ignore_ascii_case(host))?;
    let segments: Option<Vec<String>> =
        path.split('/').map(|segment| decode_component(segment).map(|segment| encode_component(&segment))).collect();
    let url = format!("https://{host}/{}", segments?.join("/"));
    Some(query.map_or_else(|| url.clone(), |query| format!("{url}?{query}")))
}

pub fn media_content_type(content_type: Option<&str>) -> String {
    let kind = content_type.unwrap_or("").split(';').next().unwrap_or("").trim().to_lowercase();
    if MEDIA_TYPE.is_match(&kind) || MANIFEST_TYPES.contains(&kind.as_str()) {
        kind
    } else {
        "application/octet-stream".into()
    }
}

/// What to answer when Reddit doesn't send the file.
#[derive(Clone, Debug, PartialEq)]
struct Failure {
    status: u16,
    location: Option<String>,
}

impl Failure {
    /// A redirect to another of Reddit's media hosts goes back through the
    /// proxy; any other redirect, and Reddit's own server errors, become 502.
    /// Other errors pass on without Reddit's error page.
    fn of(response: &upstream::Response, url: &str) -> Failure {
        let status = response.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response.header("location").unwrap_or("");
            let target = Url::parse(url).ok().and_then(|url| url.join(location).ok()).map(String::from);
            let proxied = target.as_deref().map(proxied_media_url);
            return match proxied.filter(|proxied| Some(proxied) != target.as_ref()) {
                Some(location) => Failure { status, location: Some(location) },
                None => Failure { status: 502, location: None },
            };
        }
        Failure { status: if status >= 500 { 502 } else { status }, location: None }
    }

    fn response(self) -> Response<Body> {
        let mut response = empty(self.status);
        if let Some(location) = self.location.and_then(|location| HeaderValue::from_str(&location).ok()) {
            response.headers_mut().insert(header::LOCATION, location);
        }
        response
    }
}

fn empty(status: u16) -> Response<Body> {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    response
}

fn media_headers(kind: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.extend(HeaderValue::from_str(kind).ok().map(|kind| (header::CONTENT_TYPE, kind)));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(SANDBOX_POLICY));
    headers
}

type Saved = Result<Result<Value, Failure>, String>;
type Download = Shared<BoxFuture<'static, Saved>>;

pub struct MediaProxy {
    mode: Mode,
    cache_dir: PathBuf,
    upstream: Upstream,
    /// Concurrent requests for one file share a single download.
    downloads: Arc<Mutex<HashMap<PathBuf, Download>>>,
}

struct CachePaths {
    dir: PathBuf,
    data: PathBuf,
    meta: PathBuf,
}

impl MediaProxy {
    pub fn new(mode: Mode, cache_dir: PathBuf) -> Self {
        // Bodies pass on as Reddit sends them, so Content-Length stays true.
        MediaProxy { mode, cache_dir, upstream: Upstream::new(false), downloads: Arc::default() }
    }

    /// Answers a request for `path`, the address below PREFIX.
    pub async fn serve(&self, method: &Method, path: &str, headers: &HeaderMap) -> Response<Body> {
        if method != Method::GET && method != Method::HEAD {
            let mut response = empty(405);
            response.headers_mut().insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
            return response;
        }
        let Some(url) = upstream_media_url(path) else { return empty(404) };
        let served = match self.mode {
            Mode::Stream => self.stream(method, headers, &url).await,
            Mode::Disk => self.serve_from_disk(method, headers, &url).await,
        };
        served.unwrap_or_else(|error| {
            crate::warn!(format!("Media proxy could not fetch {url}: {error}"));
            empty(502)
        })
    }

    async fn stream(&self, method: &Method, headers: &HeaderMap, url: &str) -> Result<Response<Body>, String> {
        let mut request = if method == Method::HEAD { Request::head(url) } else { Request::get(url) };
        for name in FORWARDED_REQUEST_HEADERS {
            if let Some(value) = headers.get(name).and_then(|value| value.to_str().ok()) {
                request = request.header(name, value);
            }
        }
        let upstream = fetch(&self.upstream, request).await?;
        if !(upstream.ok() || upstream.status() == 304) {
            return Ok(Failure::of(&upstream, url).response());
        }
        let mut response = empty(upstream.status());
        *response.headers_mut() = media_headers(&media_content_type(upstream.header("content-type")));
        for name in FORWARDED_RESPONSE_HEADERS {
            if let Some(value) = upstream.headers().get(&name) {
                response.headers_mut().insert(name, value.clone());
            }
        }
        if !upstream.headers().contains_key(header::CONTENT_ENCODING)
            && let Some(length) = upstream.headers().get(header::CONTENT_LENGTH)
        {
            response.headers_mut().insert(header::CONTENT_LENGTH, length.clone());
        }
        if method == Method::HEAD {
            return Ok(response);
        }
        // Answer only once Reddit's first bytes arrive (or its empty body
        // ends): a connection that drops before then becomes a 502, not an
        // empty 200 that a browser would keep under Reddit's caching headers.
        let mut body = Box::pin(upstream.stream());
        if let Some(first) = body.next().await {
            let first = first.map_err(|error| error.to_string())?;
            let url = url.to_string();
            let rest = body.inspect_err(move |error| {
                crate::debug!(format!("Media proxy stopped sending {url}: {error}"));
            });
            *response.body_mut() = Body::from_stream(stream::iter([Ok(first)]).chain(rest));
        }
        Ok(response)
    }

    fn paths(&self, url: &str) -> CachePaths {
        let key = hex(&sha256(url.as_bytes()));
        let dir = self.cache_dir.join(&key[..2]);
        CachePaths { data: dir.join(&key), meta: dir.join(format!("{key}.json")), dir }
    }

    async fn serve_from_disk(&self, method: &Method, request: &HeaderMap, url: &str) -> Result<Response<Body>, String> {
        let paths = self.paths(url);
        let meta = match read_meta(&paths.meta).await {
            Some(meta) => meta,
            None => match self.download(url, &paths).await? {
                Ok(meta) => meta,
                Err(failure) => return Ok(failure.response()),
            },
        };
        let mut headers = media_headers(meta.text("type").unwrap_or("application/octet-stream"));
        for (name, field) in [(header::CACHE_CONTROL, "cacheControl"), (header::EXPIRES, "expires")] {
            if let Some(value) = meta.text(field).and_then(|value| HeaderValue::from_str(value).ok()) {
                headers.insert(name, value);
            }
        }
        // A sweep can delete the file between the metadata read and here.
        Ok(files::send(method, request, &paths.data, headers).await.unwrap_or_else(|| empty(404)))
    }

    async fn download(&self, url: &str, paths: &CachePaths) -> Saved {
        let download = {
            let mut downloads = self.downloads.lock().unwrap();
            match downloads.get(&paths.data) {
                Some(pending) => pending.clone(),
                None => {
                    let (upstream, url) = (self.upstream.clone(), url.to_string());
                    let (dir, data, meta) = (paths.dir.clone(), paths.data.clone(), paths.meta.clone());
                    let all = self.downloads.clone();
                    let saving = tokio::spawn(async move {
                        let saved = save(&upstream, &url, &dir, &data, &meta).await;
                        all.lock().unwrap().remove(&data);
                        saved
                    });
                    let pending =
                        saving.map(|saved| saved.unwrap_or_else(|error| Err(error.to_string()))).boxed().shared();
                    downloads.insert(paths.data.clone(), pending.clone());
                    pending
                }
            }
        };
        download.await
    }
}

async fn fetch(upstream: &Upstream, request: Request) -> Result<upstream::Response, String> {
    // Without Accept: */*, i.redd.it redirects to Reddit's image page.
    let request = request
        .header("Accept", "*/*")
        .header("Accept-Encoding", "identity")
        .header("User-Agent", BROWSER_USER_AGENT)
        .manual_redirects();
    match tokio::time::timeout(HEADERS_TIMEOUT, upstream.send(request)).await {
        Ok(response) => response.map_err(|error| error.to_string()),
        Err(_) => Err("Reddit did not answer in time".into()),
    }
}

async fn read_meta(file: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(file).await.ok()?).ok()
}

/// The file goes in under a temporary name and its metadata after it, so a file
/// with metadata is always complete.
async fn save(upstream: &Upstream, url: &str, dir: &Path, data: &Path, meta: &Path) -> Saved {
    let response = fetch(upstream, Request::get(url)).await?;
    if response.status() != 200 {
        return Ok(Err(Failure::of(&response, url)));
    }
    let details = json!({
        "type": media_content_type(response.header("content-type")),
        "cacheControl": response.header("cache-control"),
        "expires": response.header("expires"),
    });
    let random = hex(&random_bytes::<18>());
    let temporary = PathBuf::from(format!("{}.{random}.tmp", data.display()));
    let write = async {
        fs::create_dir_all(dir).await?;
        let mut file = fs::File::create(&temporary).await?;
        let mut body = Box::pin(response.stream());
        while let Some(chunk) = body.next().await {
            file.write_all(&chunk?).await?;
        }
        file.flush().await?;
        fs::rename(&temporary, data).await?;
        fs::write(&temporary, details.to_string()).await?;
        fs::rename(&temporary, meta).await
    };
    if let Err(error) = write.await {
        let _ = fs::remove_file(&temporary).await;
        return Err(std::io::Error::to_string(&error));
    }
    Ok(Ok(details))
}

/// Deletes cached files last written more than `max_age` ago, including
/// downloads a crash left behind. Only names the disk store creates are
/// touched, so a MEDIA_CACHE_DIR shared with other files loses none of them.
/// Returns how many files it removed, or why one can't be, which doesn't keep
/// the others.
pub fn sweep(cache_dir: &Path, max_age: Duration, now: SystemTime) -> std::io::Result<usize> {
    let entries = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    let is_shard = |name: &str| name.len() == 2 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let mut removed = 0;
    let mut failure = None;
    for shard in entries(cache_dir) {
        let is_dir = shard.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_dir || !shard.file_name().to_str().is_some_and(is_shard) {
            continue;
        }
        for file in entries(&shard.path()) {
            if !file.file_name().to_str().is_some_and(|name| CACHE_FILE.is_match(name)) {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(file.path()) else { continue };
            let age = metadata.modified().ok().and_then(|modified| now.duration_since(modified).ok());
            if metadata.is_file() && age.is_some_and(|age| age > max_age) {
                match std::fs::remove_file(file.path()) {
                    Ok(()) => removed += 1,
                    Err(error) => failure = Some(error),
                }
            }
        }
    }
    failure.map_or(Ok(removed), Err)
}

/// Sweeps now and then hourly, unless files are kept.
pub fn schedule_sweeps(cache_dir: PathBuf, cache_hours: f64) -> Option<JoinHandle<()>> {
    let max_age = Duration::try_from_secs_f64(cache_hours * 3600.0).unwrap_or(Duration::MAX);
    if max_age.is_zero() {
        return None;
    }
    Some(tokio::spawn(async move {
        loop {
            let dir = cache_dir.clone();
            let swept = tokio::task::spawn_blocking(move || sweep(&dir, max_age, SystemTime::now())).await;
            match swept.map_err(std::io::Error::other).flatten() {
                Ok(0) => {}
                Ok(removed) => crate::debug!(format!("Media cache sweep removed {removed} files.")),
                Err(error) => crate::warn!(format!("Media cache sweep failed: {error}")),
            }
            tokio::time::sleep(SWEEP_INTERVAL.min(max_age).max(Duration::from_secs(1))).await;
        }
    }))
}

/// The proxy MEDIA_PROXY asks for, if any, with its cache folder ready.
pub fn start(data_dir: &Path) -> std::io::Result<Option<MediaProxy>> {
    let config = Config::read(data_dir);
    for warning in &config.warnings {
        crate::warn!(warning);
    }
    let Some(mode) = config.mode else { return Ok(None) };
    if mode == Mode::Disk {
        std::fs::create_dir_all(&config.cache_dir).map_err(|error| {
            let dir = config.cache_dir.display();
            std::io::Error::new(error.kind(), format!("couldn't create the media cache folder {dir}: {error}"))
        })?;
        let _sweeps = schedule_sweeps(config.cache_dir.clone(), config.cache_hours);
        let kept = if config.cache_hours > 0.0 {
            format!("for {} hours", show_number(config.cache_hours))
        } else {
            "until deleted".into()
        };
        crate::info!(format!("Media proxy: disk, keeping Reddit's media in {} {kept}", config.cache_dir.display()));
    } else {
        crate::info!("Media proxy: stream, passing Reddit's media through");
    }
    Ok(Some(MediaProxy::new(mode, config.cache_dir)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_file_reddit_never_answers_for_is_given_up() {
        let (_server, address) = upstream::tests::silent_server();
        let answer = fetch(&Upstream::new(false), Request::get(address)).await;
        assert_eq!(answer.err().unwrap(), "Reddit did not answer in time");
    }
}
